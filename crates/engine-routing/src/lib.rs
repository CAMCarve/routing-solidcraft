//! The Routing command family: a design's CNC routing job — the Job Setup and CNC Setup
//! halves, and the toolpath list.
//!
//! The family keeps the choices; the job model is `solidcraft-feature-routing`'s, the document that
//! stores it is `doc`'s, and the toolpath maths will be `solidcore-toolpath`'s (layer rule:
//! `solidcore/docs/layers.md`). `routing.job_setup` and `routing.machine_setup` read or write with
//! the same call: no parameters read the design, any parameter present writes the fields given and
//! leaves the rest untouched — the names are the setups', not the jobs', so a call that gives only
//! a name writes the name and leaves the job or machine as it is, and a key the command does not
//! know is refused rather than read as a write. Every value is parsed and the model's own checks
//! run before anything is saved, so a refusal leaves the design byte-identical; a write is one undo
//! step, taken by the session like every other design edit. `routing.list` reports the design's
//! toolpaths in cutting order, each with the state its sources and setups leave it in, and the
//! design's tools. `routing.tool.*` change the design's tools ([`tools`]); `routing.library.*` keep
//! tool libraries in the per-user data folder and copy one's tools into the design ([`libraries`]).

mod export;
pub mod libraries;
pub mod machines;
mod manage;
pub mod materials;
mod regenerate;
mod store;
mod toolpaths;
mod tools;
mod unknown;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

use solidcraft_doc::routing::RoutingJob;
use solidcraft_doc::routing_fingerprint::{ToolpathState, toolpath_state};
use solidcraft_doc::routing_place::shown_setup;
use solidcraft_engine::cmd::CommandSpec;
use solidcraft_engine::params::{bad, bool_, num, str_};
use solidcraft_engine::schema::routing::{
    JobSetupParams, JobSetupResult, JobSetupState, LibraryImportParams, LibraryListParams, LibraryListed, LibraryNewParams, LibraryOpenParams,
    LibraryOpened, LibrarySaveParams, LibrarySaved, ListParams, ListResult, MachineAddParams, MachineCopyParams, MachineDeleteParams,
    MachineEditParams, MachineExportParams, MachineImportParams, MachineLinkState, MachineListParams, MachineListed, MachineReset, MachineResult,
    MachineSetting, MachineSetupParams, MachineSetupResult, MachineSetupState, MachinesExported, MachinesImported, MachinesRestored,
    MaterialAddParams, MaterialCopyParams, MaterialDeleteParams, MaterialEditParams, MaterialImportParams, MaterialListParams, MaterialListed,
    MaterialResult, MaterialsImported, MaterialsRestored, RoutingDatum, RoutingDialect, RoutingFlip, RoutingGcodeUnits, RoutingHeadDirection,
    RoutingJobType, RoutingJobUnits, RoutingLaserSetupParams, RoutingLaserSetupState, RoutingModelPosition, RoutingResolution, RoutingRotaryWord,
    RoutingSpindleStart, RoutingToolChange, RoutingToolKind, RoutingToolpathState, RoutingZZero, ToolAddParams, ToolCopyParams, ToolDeleteParams,
    ToolEditParams, ToolResult, ToolpathChamferParams, ToolpathDragKnifeParams, ToolpathDrillBankParams, ToolpathDrillParams, ToolpathEntry,
    ToolpathFinishing3dParams, ToolpathFlutingParams, ToolpathInlayParams, ToolpathKeyholeParams, ToolpathLaserPictureParams,
    ToolpathLaserProfileParams, ToolpathMouldingParams, ToolpathPaths, ToolpathPathsParams, ToolpathPhotoVcarveParams, ToolpathPocketParams,
    ToolpathPrismParams, ToolpathProfileParams, ToolpathQuickEngraveParams, ToolpathRoughing3dParams, ToolpathRoundingParams, ToolpathSaved,
    ToolpathSketchCarveParams, ToolpathStraightInlayParams, ToolpathTextureParams, ToolpathThreadMillParams, ToolpathVcarveParams,
};
use solidcraft_engine::schema::{TypedContract, output_schema_for};
use solidcraft_engine::{EngineError, Result, Session};
use solidcraft_feature_routing::{
    Datum, Dialect, Flip, HeadDirection, JobSetup, JobType, JobUnits, LaserSetup, Machine, MachineSetup, Machines, ModelPosition, Resolution,
    RotaryWord, SpindleStart, ToolChange, ToolKind, Units, ZZero,
};

const JOB_SETUP: &str = "routing.job_setup";
const MACHINE_SETUP: &str = "routing.machine_setup";
const LIST: &str = "routing.list";

const JOB_SETUP_CONTRACT: TypedContract<JobSetupParams> = TypedContract::new();
const MACHINE_SETUP_CONTRACT: TypedContract<MachineSetupParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<ListParams> = TypedContract::new();
const TOOL_ADD_CONTRACT: TypedContract<ToolAddParams> = TypedContract::new();
const TOOL_EDIT_CONTRACT: TypedContract<ToolEditParams> = TypedContract::new();
const TOOL_COPY_CONTRACT: TypedContract<ToolCopyParams> = TypedContract::new();
const TOOL_DELETE_CONTRACT: TypedContract<ToolDeleteParams> = TypedContract::new();
const LIBRARY_OPEN_CONTRACT: TypedContract<LibraryOpenParams> = TypedContract::new();
const LIBRARY_SAVE_CONTRACT: TypedContract<LibrarySaveParams> = TypedContract::new();
const LIBRARY_NEW_CONTRACT: TypedContract<LibraryNewParams> = TypedContract::new();
const LIBRARY_IMPORT_CONTRACT: TypedContract<LibraryImportParams> = TypedContract::new();
const LIBRARY_LIST_CONTRACT: TypedContract<LibraryListParams> = TypedContract::new();
const MATERIAL_LIST_CONTRACT: TypedContract<MaterialListParams> = TypedContract::new();
const MATERIAL_ADD_CONTRACT: TypedContract<MaterialAddParams> = TypedContract::new();
const MATERIAL_EDIT_CONTRACT: TypedContract<MaterialEditParams> = TypedContract::new();
const MATERIAL_COPY_CONTRACT: TypedContract<MaterialCopyParams> = TypedContract::new();
const MATERIAL_IMPORT_CONTRACT: TypedContract<MaterialImportParams> = TypedContract::new();
const MATERIAL_DELETE_CONTRACT: TypedContract<MaterialDeleteParams> = TypedContract::new();
const MACHINE_LIST_CONTRACT: TypedContract<MachineListParams> = TypedContract::new();
const MACHINE_ADD_CONTRACT: TypedContract<MachineAddParams> = TypedContract::new();
const MACHINE_EDIT_CONTRACT: TypedContract<MachineEditParams> = TypedContract::new();
const MACHINE_COPY_CONTRACT: TypedContract<MachineCopyParams> = TypedContract::new();
const MACHINE_DELETE_CONTRACT: TypedContract<MachineDeleteParams> = TypedContract::new();
const MACHINE_IMPORT_CONTRACT: TypedContract<MachineImportParams> = TypedContract::new();
const MACHINE_EXPORT_CONTRACT: TypedContract<MachineExportParams> = TypedContract::new();
const TOOLPATH_PROFILE_CONTRACT: TypedContract<ToolpathProfileParams> = TypedContract::new();
const TOOLPATH_LASER_PICTURE_CONTRACT: TypedContract<ToolpathLaserPictureParams> = TypedContract::new();
const TOOLPATH_LASER_PROFILE_CONTRACT: TypedContract<ToolpathLaserProfileParams> = TypedContract::new();
const TOOLPATH_POCKET_CONTRACT: TypedContract<ToolpathPocketParams> = TypedContract::new();
const TOOLPATH_PLACES_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathPlacesParams> = TypedContract::new();
const TOOLPATH_PATHS_CONTRACT: TypedContract<ToolpathPathsParams> = TypedContract::new();
const TOOLPATH_SELECT_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathSelectParams> = TypedContract::new();
const TEMPLATE_SAVE_CONTRACT: TypedContract<solidcraft_engine::schema::routing::TemplateSaveParams> = TypedContract::new();
const TEMPLATE_LOAD_CONTRACT: TypedContract<solidcraft_engine::schema::routing::TemplateLoadParams> = TypedContract::new();
const REGENERATE_CONTRACT: TypedContract<solidcraft_engine::schema::routing::RegenerateParams> = TypedContract::new();
const ADOPT_CONTRACT: TypedContract<solidcraft_engine::schema::routing::RegenerateAdoptParams> = TypedContract::new();
const RENAME_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathRenameParams> = TypedContract::new();
const ENABLE_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathEnableParams> = TypedContract::new();
const UPDATE_TOOLS_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathUpdateToolsParams> = TypedContract::new();
const MOVE_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathMoveParams> = TypedContract::new();
const REORDER_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathReorderParams> = TypedContract::new();
const DELETE_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathDeleteParams> = TypedContract::new();
const DUPLICATE_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathDuplicateParams> = TypedContract::new();
const MERGE_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathMergeParams> = TypedContract::new();
const UNMERGE_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ToolpathUnmergeParams> = TypedContract::new();
const EXPORT_GCODE_CONTRACT: TypedContract<solidcraft_engine::schema::routing::ExportGcodeParams> = TypedContract::new();
const TOOLPATH_DRILL_BANK_CONTRACT: TypedContract<ToolpathDrillBankParams> = TypedContract::new();
const TOOLPATH_ROUNDING_CONTRACT: TypedContract<ToolpathRoundingParams> = TypedContract::new();
const TOOLPATH_DRILL_CONTRACT: TypedContract<ToolpathDrillParams> = TypedContract::new();
const TOOLPATH_KEYHOLE_CONTRACT: TypedContract<ToolpathKeyholeParams> = TypedContract::new();
const TOOLPATH_DRAG_KNIFE_CONTRACT: TypedContract<ToolpathDragKnifeParams> = TypedContract::new();
const TOOLPATH_THREAD_MILL_CONTRACT: TypedContract<ToolpathThreadMillParams> = TypedContract::new();
const TOOLPATH_CHAMFER_CONTRACT: TypedContract<ToolpathChamferParams> = TypedContract::new();
const TOOLPATH_VCARVE_CONTRACT: TypedContract<ToolpathVcarveParams> = TypedContract::new();
const TOOLPATH_INLAY_CONTRACT: TypedContract<ToolpathInlayParams> = TypedContract::new();
const TOOLPATH_STRAIGHT_INLAY_CONTRACT: TypedContract<ToolpathStraightInlayParams> = TypedContract::new();
const TOOLPATH_TEXTURE_CONTRACT: TypedContract<ToolpathTextureParams> = TypedContract::new();
const TOOLPATH_SKETCH_CARVE_CONTRACT: TypedContract<ToolpathSketchCarveParams> = TypedContract::new();
const TOOLPATH_PRISM_CONTRACT: TypedContract<ToolpathPrismParams> = TypedContract::new();
const TOOLPATH_ROUGHING_3D_CONTRACT: TypedContract<ToolpathRoughing3dParams> = TypedContract::new();
const TOOLPATH_MOULDING_CONTRACT: TypedContract<ToolpathMouldingParams> = TypedContract::new();
const TOOLPATH_FINISHING_3D_CONTRACT: TypedContract<ToolpathFinishing3dParams> = TypedContract::new();
const TOOLPATH_PHOTO_VCARVE_CONTRACT: TypedContract<ToolpathPhotoVcarveParams> = TypedContract::new();
const TOOLPATH_QUICK_ENGRAVE_CONTRACT: TypedContract<ToolpathQuickEngraveParams> = TypedContract::new();
const TOOLPATH_FLUTING_CONTRACT: TypedContract<ToolpathFlutingParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(JOB_SETUP, "Job Setup", solidcraft_engine::checked!("routing.job_setup", run_job_setup))
        .icon("routing_job_setup")
        .contract(&JOB_SETUP_CONTRACT)
        .output(output_schema_for::<JobSetupResult>)
        .params(
            "no parameters (or all absent) reads the design's Job Setup; any field present writes the fields given and leaves the rest, \
             the model's own checks before anything is saved, a refusal leaving the design unchanged; material_name alone writes the \
             name and leaves the job as it is, and a field the command does not know is refused \
             -> job (the Job Setup's fields, or null when the design has none), material_name?; \
             fields: job_type? (single_sided|double_sided), units? (mm|in), width?/height?/thickness? (mm > 0; giving a width, height, x or y turns fit_to_part off), \
             fit_to_part? (no size set: the material is the box that just holds the part, which is what the toolpaths cut and the bodies there; \
             a new job's default), \
             x?/y? (mm: the material's lower-left corner in the design), \
             datum? (lower_left|lower_right|upper_left|upper_right|center), use_offset?, offset_x?/offset_y? (mm), \
             z_zero? (surface|bed), zero_same_side?, flip? (end_over_end|side_over_side), resolution? (standard|high|very_high), \
             model_position? (gap_above|gap_below), model_gap? (mm >= 0), material_name? (empty clears)",
        ),
    CommandSpec::new(MACHINE_SETUP, "CNC Setup", solidcraft_engine::checked!("routing.machine_setup", run_machine_setup))
        .icon("routing_machine_setup")
        .contract(&MACHINE_SETUP_CONTRACT)
        .output(output_schema_for::<MachineSetupResult>)
        .params(
            "no parameters (or all absent) reads the design's CNC Setup; any field present writes the fields given and leaves the rest, \
             the model's own checks before anything is saved, a refusal leaving the design unchanged; machine_name alone writes the \
             name and leaves the machine as it is, and a field the command does not know is refused \
             -> machine (the CNC Setup's fields, or null when the design has none), machine_name?, \
             machine_link ({name, id?, in_list, changed, overrides: [names]}: the job's machine against the user's list — whether it is \
             still there, whether its definition has changed since the job picked it, and which settings the job overrides — or null when \
             the design has no machine), laser (the laser's settings, or null while none are saved); \
             fields: safe_z? (mm > 0), plunge_gap? (mm >= 0, not above the clearance), model_position? (gap_above|gap_below), \
             model_gap? (mm >= 0), home_x?/home_y? (mm), home_z? (mm > 0), return_home?, units? (mm|inch), \
             tool_change? (pause|m6), spindle_delay_s? (0..600), spindle_start? (pause|wait|none), \
             change_spot? (before a tool change the head goes to a spot on the material that no toolpath cuts, so the new tool is \
             zeroed on uncut stock; default on; an export whose cuts pass over it, or with it off the material, is refused), \
             change_spot_x?/change_spot_y? (the spot, mm in from the material's front-left corner, 0 or more; default 25.4), \
             dialect? (grbl|mach|masso|linux_cnc|marlin), machine_name? (empty clears, and with it the design's copy of the machine; \
             a new name on a job already linked drops the copy the same way and links by name where the list has that machine — the \
             name is what the job's cutting data and tool numbers are looked up by, so it never sits on another machine's settings), \
             machine? (a machine of the user's list by name or id, any case: copies every setting the machine holds into the job's \
             CNC Setup and laser settings and sets machine_name; fields given in the same call override the copied ones; the design \
             keeps its own copy and nothing is written back to the machine; a job with no tool library yet takes the machine's \
             default one, as routing.library.open would, and one that chose a library keeps it; a machine_name given in the same call must be the machine's \
             own name or id, and a different one is refused; a machine that pins no units takes the job's units, and reset and update \
             reset puts them back — G-code units that differ from the job's read as an override, which update keeps like any other), \
             reset? (\"all\", or a list of the settings to put back to the machine's values: safe_z, plunge_gap, home_x, home_y, home_z, \
             return_home, units, tool_change, spindle_delay_s, spindle_start, dialect, change_spot (with its X and Y), laser_s_max, laser_dynamic_power, \
             laser_enable_steppers, laser_air_assist_codes, laser_return_home; needs the job on a machine in the list), \
             update? (bring the machine's current values for the settings the job does not override, and leave the overrides alone: \
             for a machine edited after the job picked it), \
             laser? ({s_max? (S at full power, \
             1..100000), dynamic_power? (M4, else M3), enable_steppers? (M17 first), air_assist_codes? (M8/M9), return_home?}: \
             written apart from the machine's fields, over what the design holds; null puts back the defaults)",
        ),
    CommandSpec::new(LIST, "Toolpaths", solidcraft_engine::checked!("routing.list", run_list))
        .icon("routing_list")
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<ListResult>)
        .params(
            "no parameters -> toolpaths: [{id, name, kind (an object tagged with type), sources (count), state \
                 (up_to_date|stale|never_computed|needs_attention), why?}] in cutting order; empty when the design has no routing job yet; \
                 tools: the design's tools (as routing.tool.add returns them); library: the tool library they came from, or null; \
                 material_name, material, machine_name: the job's, as routing.job_setup and routing.machine_setup give them, or null; \
                 machine_link: the job's machine against the user's list, as routing.machine_setup gives it, or null; \
                 machine: the design's copy of its machine (kind: spindle, laser; its settings and limits), as routing.machine.list gives one, or null",
        )
        .read_only(),
    CommandSpec::new(toolpaths::PROFILE, "Profile", solidcraft_engine::checked!("routing.toolpath.profile", toolpaths::run_profile))
        .icon("routing_profile")
        .contract(&TOOLPATH_PROFILE_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a profile toolpath, created or updated -> toolpath (its id, name, kind as held, sources (count), state, why?); \
             id? (update the toolpath it names; absent: create), name? (create: default the next free \"Profile N\"; update: no \
             other toolpath's), tool (create: required, a design tool's id, name or number on the job's machine; update: keeps \
             the toolpath's when absent), sources (create: required, at least one `profiles` or `curves` source; update: keeps when absent); \
             kind fields, each writing only the one given: depth? (mm > 0), side? (outside|inside|on), direction? \
             (climb|conventional), allowance? (mm, negative cuts into the part), ramp_angle_deg? (degrees; 0: plunge), tabs? \
             (count >= 0), tab_spacing? (mm >= 0), tab_shape? (flat|ramped), tab_avoid_corners?, tab_length? (mm > 0), \
             tab_thickness? (mm > 0), tab_points? (tabs placed by hand, as routing.toolpath.places gives them; they take the \
             place of the counted ones), final_pass? (mm >= 0), final_pass_reversed?, passes? (tool|count|last|each: equal passes by the tool, pass_count? equal ones, the tool's then a last_pass? mm thick, or \
             the depths pass_depths? [mm] lists), step? (mm > 0), start_depth? (mm >= 0: the cut \
             starts this far down), order? (as_selected|optimized|left_to_right|bottom_to_top|grid; a shape inside another is \
             always cut first), start_at? (outline|nearest|bottom_left|bottom|bottom_right|left|right|top_left|top|top_right|\
             picked), start_points? (for picked, as tab_points), lead? (none|straight|arc), lead_length? (mm), lead_angle_deg?, \
             lead_radius? (mm), lead_out?, overcut? (mm >= 0), sharp_outside_corners?, sharp_inside_corners? (a V-bit's), ramp? \
             (smooth|zigzag|spiral), ramp_distance? (mm; 0: by ramp_angle_deg), ramp_on_lead?, open_side? (on|left|right of each \
             open line, as drawn); shapes picked from one sketch that touch are cut along the outline they make together, whichever \
             the side; a `curves` source is cut as picked and never joined to other shapes: each shape its lines close is cut \
             on its own on the side asked, found even where they don't join end to end, and each line that closes none on or \
             beside it as open_side says, with a warning when the side is outside or inside; the model's own checks before anything is saved, \
             a refusal leaving the design unchanged",
        ),
    CommandSpec::new(toolpaths::LASER_PROFILE, "Laser Profile (experimental)", solidcraft_engine::checked!("routing.toolpath.laser_profile", toolpaths::run_laser_profile))
        .icon("routing_laser")
        .contract(&TOOLPATH_LASER_PROFILE_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "Experimental: not yet tried on a real laser. Check the file, frame it and watch the first cut. \
             a laser profile toolpath, created or updated -> toolpath (its id, name, kind as held, sources (count), state, why?); \
             id? (update the toolpath it names; absent: create), name? (create: default the next free \"Laser Profile N\"; update: no \
             other toolpath's), tool (create: required, a design laser's id, name or number on the job's machine; update: keeps \
             the toolpath's when absent), sources (create: required, at least one `profiles` or `curves` source; update: keeps when absent); \
             kind fields, each writing only the one given: side? (outside|inside|on), allowance? (mm, negative cuts into the part), \
             order? (each_pass|each_shape), bridges? (count >= 0), bridge_spacing? (mm >= 0), bridge_length? (mm > 0 when bridges \
             are on), bridge_avoid_corners?, step? (mm > 0), lead? (none|straight|arc), lead_length? (mm), lead_angle_deg?, \
             lead_radius? (mm), lead_out?, overcut? (mm >= 0), power_pct? (0: the tool's own, otherwise above 0 and at most 100), \
             feed? (mm/min; 0: the tool's own), fill? (none|hatch|cross_hatch), fill_spacing? (mm > 0), fill_angle_deg?, \
             fill_only? (bool: the fill without the outline), overscan? (mm >= 0: the head runs on past each fill line's ends, \
             the laser off), repeats? (1..100: the whole toolpath over again), start_at? (outline|bottom_left|bottom|bottom_right|left|right|top_left|top|top_right: \
             where each closed cut starts, so a square cut-out's lead starts along an edge with room); shapes picked from one sketch that touch are \
             cut along the outline they make together; a `curves` source whose lines close is cut too, as picked; the tool must be a laser, and the cut has no depth — the power, the feed and the passes come off \
             the tool, which power_pct and feed may set over for this toolpath alone; the model's own checks before anything is \
             saved, a refusal leaving the design unchanged",
        ),
    CommandSpec::new(toolpaths::POCKET, "Pocket", solidcraft_engine::checked!("routing.toolpath.pocket", toolpaths::run_pocket))
        .icon("routing_pocket")
        .contract(&TOOLPATH_POCKET_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a pocket toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); the same create/update \
             shape, the pocket's kind fields: depth? (mm > 0), style? (offset|raster), direction? (climb|conventional; a \
             raster's lines run both ways, its lap of the edge this way), raster_angle_deg? (degrees), allowance? (mm), ramp_angle_deg? (degrees; 0: plunge), final_pass? (mm >= 0), passes? (tool|count|last|each: equal passes by the tool, pass_count? equal ones, the tool's then a last_pass? mm thick, or \
             the depths pass_depths? [mm] lists), step? (mm > 0), \
             start_depth? (mm >= 0), more_tools? ([design tools]: smaller ones that clear, in turn, what the tool before could not \
             reach; kept for pockets saved with them, a new one cuts with one tool), rest_from? (an earlier pocket's id or name, or \
             null: a finishing pocket, cutting that pocket's shapes to its depth with its own tool, only its corners, narrow places \
             and walls, no floor; it takes no sources, material_side or copies), edge_pass? (first|last|none: a raster's lap of the edge), ramp_distance? (mm; 0: by ramp_angle_deg), order? \
             (as routing.toolpath.profile's)",
        ),
    CommandSpec::new(toolpaths::DRILL_BANK, "Drill Bank", solidcraft_engine::checked!("routing.toolpath.drill_bank", toolpaths::run_drill_bank))
        .icon("routing_drill_bank")
        .contract(&TOOLPATH_DRILL_BANK_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a drill bank toolpath, created or updated -> toolpath (as routing.toolpath.profile returns): rows of circles drilled by \
             the machine's drill head, every spindle in a hole at each plunge; circles of another size than the drills, and rows \
             shorter than the head, are left out and counted in the warnings; kind fields: spindles? (2 to 32), spacing? (mm > the \
             drills' diameter), direction? (x_plus|x_minus|y_plus|y_minus: where the others stand from the first) (a create takes \
             the three from the job's machine; the export refuses a machine whose head is another), depth? (mm > 0), peck? (mm; 0: in \
             one go), full_retract?, retract_gap? (mm, up to 10), dwell_s?, dwell_each_peck?, start_depth? (mm), order? \
             (as_selected|optimized|left_to_right|bottom_to_top|grid)",
        ),
    CommandSpec::new(toolpaths::ROUNDING, "Rounding", solidcraft_engine::checked!("routing.toolpath.rounding", toolpaths::run_rounding))
        .icon("routing_rounding")
        .contract(&TOOLPATH_ROUNDING_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a rounding toolpath, created or updated -> toolpath (as routing.toolpath.profile returns): the job's square blank \
             turned round on the machine's rotary axis under a flat end mill, level by level; no sources, it cuts the job's \
             material (Y size and thickness the same, single sided, Z zero on its top); id?, name?, tool; kind fields: diameter? \
             (the finished one, mm; a create: the blank's side), start_x? (mm from the blank's lower X end), length? (mm; a create: \
             all but 10 mm at each end), allowance? (mm left all round); the export needs a machine with a rotary axis and a \
             clearance height 2 mm above the turning corners",
        ),
    CommandSpec::new(toolpaths::DRILL, "Drilling", solidcraft_engine::checked!("routing.toolpath.drill", toolpaths::run_drill))
        .icon("routing_drill")
        .contract(&TOOLPATH_DRILL_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a drilling toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); the same create/update \
             shape, sources picking circles (a `profiles` source with no loops: every circle of the sketch; loops or a `curves` \
             source: the circles among those curves), a drill or end mill; kind fields: depth? (mm > 0), peck? (mm >= 0; 0: one \
             go; at most 1,000 pecks a hole), full_retract?, retract_gap? (mm, above 0 to 10; default 0.5: the short retract's lift and \
             the gap above the last peck), dwell_s? (0..600), dwell_each_peck? (bool: pause after every peck, not only at the bottom), min_diameter?/max_diameter? (mm >= 0; 0: no limit), \
             start_depth? (mm >= 0), order? (as routing.toolpath.profile's)",
        ),
    CommandSpec::new(toolpaths::KEYHOLE, "Keyhole Slot", solidcraft_engine::checked!("routing.toolpath.keyhole", toolpaths::run_keyhole))
        .icon("routing_keyhole")
        .contract(&TOOLPATH_KEYHOLE_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "keyhole slots for hanging, created or updated -> toolpath (as routing.toolpath.profile returns); the same create/update \
             shape, sources picking circles as routing.toolpath.drill's (a slot starts at each circle's centre), a keyhole bit; kind \
             fields: depth? (mm > 0, at least the bit's head height, its cutting length), length? (mm > 0, at most 1,000), angle_deg? \
             (degrees anticlockwise from +X; 90: up), start_depth? (mm >= 0), order? (as routing.toolpath.profile's). The bit plunges to \
             the full depth in one go, runs the slot and back, and lifts out where it went in",
        ),
    CommandSpec::new(toolpaths::DRAG_KNIFE, "Drag Knife", solidcraft_engine::checked!("routing.toolpath.drag_knife", toolpaths::run_drag_knife))
        .icon("routing_drag_knife")
        .contract(&TOOLPATH_DRAG_KNIFE_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a drag knife's cut along picked curves, open and closed, created or updated -> toolpath (as routing.toolpath.profile \
             returns); the same create/update shape, `curves` or `profiles` sources as routing.toolpath.quick_engrave's (picked \
             shapes are cut out along their joined outline, holes included, never a line between two that touch; picked curves \
             as drawn; a whole sketch: its shapes cut out the same way, then each piece of its lines that lies on no shape's edge, as drawn), a drag knife \
             (its blade_offset is how far the tip trails the axis); kind fields: depth? (mm > 0), swivel_angle_deg? (0..180: a \
             sharper turn swivels the blade in place), overcut? (mm, at least the blade offset: how far a closed curve runs on past \
             its start), passes? (1..10: each curve cut again, lifting between), start_depth? (mm >= 0), order? (as \
             routing.toolpath.profile's). The blade is taken to point along +X when the toolpath starts, and is turned back to +X \
             at its end",
        ),
    CommandSpec::new(
        toolpaths::THREAD_MILL,
        "Thread Milling",
        solidcraft_engine::checked!("routing.toolpath.thread_mill", toolpaths::run_thread_mill),
    )
    .icon("routing_thread_mill")
    .contract(&TOOLPATH_THREAD_MILL_CONTRACT)
    .output(output_schema_for::<ToolpathSaved>)
    .params(
        "a thread-milling toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); sources picking \
             circles as for drilling, a thread mill; kind fields: pitch? (mm > 0), length? (mm > 0), internal?, right_hand?, \
             major_diameter? (mm >= 0; 0: the circle's), thread_depth? (mm >= 0; 0: 0.6134 x pitch), radial_passes? (1..100; the \
             turns, length over pitch, times the radial passes at most 2,000), min_diameter?/max_diameter? (mm >= 0), start_depth? (mm >= 0), order?, \
             fit_allowance? (mm >= 0: the thread cut that much looser), direction? (climb|conventional; the hand is kept), \
             tool_points? (1..100: a multi-point tool, a turn per band of its points), clear_first? (bool: a hole bored to the \
             thread's minor diameter first; holes only, the tool needs a pass depth)",
    ),
    CommandSpec::new(toolpaths::CHAMFER, "Chamfer", solidcraft_engine::checked!("routing.toolpath.chamfer", toolpaths::run_chamfer))
        .icon("routing_chamfer")
        .contract(&TOOLPATH_CHAMFER_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a chamfer toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); `profiles` sources, a \
             V-bit or a ball nose; kind fields: width? (mm, more than the V-bit's tip radius), size_by? (width|depth; default width), \
             depth? (mm > 0, when sized by depth), overcut? (mm 0..50: deeper along the same face so the tip ends off the edge; \
             not with line_at top), line_at? (bottom|top: the drawn line at the bevel's bottom, the default, or its top), \
             angle_deg? (a ball nose's face angle from vertical, 1..89; default 45), side? (outside|inside), direction? \
             (climb|conventional), step? (mm >= 0.01), start_depth? (mm >= 0), order?; at most 1,000 passes: of the V-bit's pass \
             depth, or a ball nose's stepover down the face",
        ),
    CommandSpec::new(toolpaths::VCARVE, "V-Carve", solidcraft_engine::checked!("routing.toolpath.vcarve", toolpaths::run_vcarve))
        .icon("routing_vcarve")
        .contract(&TOOLPATH_VCARVE_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a V-carve toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); `profiles` sources, a \
             V-bit (its angle is the carve's); kind fields: max_depth? (mm > 0), clear_tool? (a design end mill or bull nose \
             clearing the capped floor; null: none), stepover? (0.05..0.95), stepdown? (mm >= 0; 0: one layer), floor_ridge? \
             (mm >= 0), sharpen_corners? (bool: carry the carve into each outside corner so it comes out sharp), ramp_angle_deg? (0..45), ramp_distance? (mm; 0: by the angle), \
             more_clear_tools? ([design tools], each clearing what the one before could not reach), clear_style? (offset|raster), \
             clear_angle_deg?, clear_direction? (climb|conventional), start_depth? (mm >= 0), order?, start_at?, start_points? \
             (as routing.toolpath.profile's), step? (mm >= 0.01); at most 1,000 layers or floor passes",
        ),
    CommandSpec::new(toolpaths::INLAY, "V-Carve Inlay", solidcraft_engine::checked!("routing.toolpath.inlay", toolpaths::run_inlay))
        .icon("routing_inlay")
        .contract(&TOOLPATH_INLAY_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a V-carve inlay toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); `profiles` sources, a \
             V-bit; kind fields: pocket_depth? (mm > start_depth), pocket_start_depth? (mm >= 0: the pocket starts this far down), start_depth? (mm >= 0: the plug's), male_depth? (mm > 0), margin? (mm >= \
             0), plug_to_edge? (bool: the plug's background out to the material's edges, in place of the margin; not with part \
             both, and the material needs a size), part? (both|female|male; a plug needs clear_tool), and the V-carve's clear_tool?, stepover?, stepdown?, \
             floor_ridge?, sharpen_corners?, ramp_angle_deg?, ramp_distance?, more_clear_tools?, clear_style?, clear_angle_deg?, clear_direction?, order?, step?",
        ),
    CommandSpec::new(
        toolpaths::STRAIGHT_INLAY,
        "Straight Inlay",
        solidcraft_engine::checked!("routing.toolpath.straight_inlay", toolpaths::run_straight_inlay),
    )
    .icon("routing_straight_inlay")
    .contract(&TOOLPATH_STRAIGHT_INLAY_CONTRACT)
    .output(output_schema_for::<ToolpathSaved>)
    .params(
        "a straight-sided inlay toolpath, created or updated -> toolpath (as routing.toolpath.profile returns): a pocket and \
         its mirrored plug, both pocketed with flat end mills, every corner rounded to the smallest tool's radius so the plug \
         seats; `profiles` sources, an end mill; kind fields: the pocket's (depth? is the pocket's depth, and every field \
         of routing.toolpath.pocket but allowance), clearance? (mm >= 0, each side; default 0.1), plug_height? (mm >= \
         depth: how deep the plug's background is cleared), margin? (mm >= 0), plug_to_edge? (bool: the plug's background \
         out to the material's edges; not with part both, and the material needs a size), part? (both|female|male)",
    ),
    CommandSpec::new(toolpaths::TEXTURE, "Texture", solidcraft_engine::checked!("routing.toolpath.texture", toolpaths::run_texture))
        .icon("routing_texture")
        .contract(&TOOLPATH_TEXTURE_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a texture toolpath, created or updated -> toolpath (as routing.toolpath.profile returns): short scoops of a round-nosed \
             bit in rows across the picked closed shapes, for a hand-tooled look; `profiles` sources, a ball nose, bull nose or \
             tapered ball nose; kind fields: depth? (mm > 0: the deepest any scoop goes), length? (mm > 0, at most 1,000: a scoop's \
             length), spacing? (mm > 0: between the rows), spread? (0..1: how much each scoop's length and place vary, and its \
             depth only shallower), angle_deg? (the strokes' direction, degrees anticlockwise from +X), seed? (whole number: \
             another pattern from the same settings), step? (mm), start_depth? (mm >= 0). Nothing is cut outside the shapes: the \
             scoops stay in from their edges by the width the bit cuts at the depth",
        ),
    CommandSpec::new(toolpaths::SKETCH_CARVE, "Sketch Carving", solidcraft_engine::checked!("routing.toolpath.sketch_carve", toolpaths::run_sketch_carve))
        .icon("routing_sketch_carve")
        .contract(&TOOLPATH_SKETCH_CARVE_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a sketch carving toolpath, created or updated -> toolpath (as routing.toolpath.profile returns): the look of a pencil \
             sketch along the picked curves, many short V-bit strokes that wander a little and dip in and out; sources picking \
             the lines (a `profiles` source with no loops: every line of the sketch; loops or a `curves` source: those curves), \
             a V-bit; kind fields: depth? (mm > 0: the deepest a stroke goes), length? (mm > 0, at most 1,000: a \
             stroke's length), spacing? (mm > 0, at most the length: how far along each stroke starts from the last), wander? (mm \
             >= 0: how far a stroke strays either side of the line), layers? (1..5: strokes laid over each line), hatch? \
             (none|across: short strokes across the line), hatch_length? (mm > 0), hatch_spacing? (mm > 0), hatch_angle_deg? \
             (above 0, below 180: to the line), spread? (0..1: how much each stroke's length and place vary, and its depth only \
             shallower), seed? (whole number: another pattern from the same settings), start_depth? (mm >= 0), order? \
             (as_selected|optimized|left_to_right|bottom_to_top|grid). Strokes end at sharp corners and start again there",
        ),
    CommandSpec::new(toolpaths::ROUGHING_3D, "3D Roughing", solidcraft_engine::checked!("routing.toolpath.roughing_3d", toolpaths::run_roughing_3d))
        .icon("routing_roughing_3d")
        .contract(&TOOLPATH_ROUGHING_3D_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a 3D roughing toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); one `body` source, or one \
             `canvas` source (its picture as a relief); an end mill, ball nose, bull nose or tapered ball nose (its pass depth steps \
             down, its step-over steps across); kind fields: image? ({width?, x?, y?, invert?, depth?}, a canvas's only: where the \
             picture lies, mm, and how deep black carves), allowance? (mm >= 0), ramp_angle_deg? (0: plunge), scale? (> 0), z_scale? (> 0), top_offset? (mm), resolution? (mm >= 0; \
             0: automatic, finer with the Job Setup's resolution), boundary? (around: the model and round it|model|material|shape: the closed profiles given as `profiles` sources beside the \
             model), boundary_offset? (mm), pattern? (offset|raster|surface: \
             each level's lines follow the surface), raster_angle_deg?, edge_pass? (first|last|none), depth_order? (each_level|each_area)",
        ),
    CommandSpec::new(
        toolpaths::FINISHING_3D,
        "3D Finishing",
        solidcraft_engine::checked!("routing.toolpath.finishing_3d", toolpaths::run_finishing_3d),
    )
    .icon("routing_finishing_3d")
    .contract(&TOOLPATH_FINISHING_3D_CONTRACT)
    .output(output_schema_for::<ToolpathSaved>)
    .params(
        "a 3D finishing toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); one `body` source, or one \
         `canvas` source (its picture as a relief); usually a ball nose (its step-over is the line spacing); kind fields: image? \
         ({width?, x?, y?, invert?, depth?}, a canvas's only), direction? (x|y|xy), allowance? (mm >= 0), tolerance? (mm >= 0), \
         scale? (> 0), z_scale? (> 0), top_offset? (mm), resolution? (mm >= 0; 0: automatic), boundary? (around: the model and round it|model|material|shape: the closed profiles given as `profiles` sources beside the \
         model), boundary_offset? (mm), pattern? (raster|offset), direction? \
         also takes angle, with raster_angle_deg?, cut_direction? (climb|conventional, an offset's loops), retract? (lift between \
         the loops), more_tools? ([design tools]: finer ones that go over the detail left by the one before), least_detail? (mm \
         left standing worth going back for), rest_offset? (mm past it)",
    ),
    CommandSpec::new(
        toolpaths::PHOTO_VCARVE,
        "Photo V-Carve",
        solidcraft_engine::checked!("routing.toolpath.photo_vcarve", toolpaths::run_photo_vcarve),
    )
    .icon("routing_photo_vcarve")
    .contract(&TOOLPATH_PHOTO_VCARVE_CONTRACT)
    .output(output_schema_for::<ToolpathSaved>)
    .params(
        "a Photo V-carve toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); one `canvas` source; a \
         V-bit; kind fields: width? (mm > 0), x?, y? (the picture's lower-left corner, mm), invert?, line_spacing? (mm > 0), \
         max_depth? (mm >= 0; 0: where grooves meet), min_depth? (mm >= 0), direction? (x|y|angle|follow; follow: grooves alongside a \
         drawn line, its `curves` given as sources beside the canvas, joining end to end), line_angle_deg? (degrees from X, with \
         angle), cross_hatch? (bool: a second set at 90 degrees; not with follow), lift_length? (mm >= 0), start_depth? (mm >= 0)",
    ),
    CommandSpec::new(
        toolpaths::LASER_PICTURE,
        "Laser Picture (experimental)",
        solidcraft_engine::checked!("routing.toolpath.laser_picture", toolpaths::run_laser_picture),
    )
    .icon("routing_laser_picture")
    .contract(&TOOLPATH_LASER_PICTURE_CONTRACT)
    .output(output_schema_for::<ToolpathSaved>)
    .params(
        "a laser picture toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); one `canvas` source; a \
         laser; kind fields: width? (mm > 0), x?, y? (the picture's lower-left corner, mm), invert?, line_spacing? (mm >= 0.02), \
         line_angle_deg? (degrees from X), shading? (grayscale: the power follows the shade|dots|pattern: dots at one power), \
         power_pct? (black's; 0: the tool's own), min_power_pct? (the lightest shade's, with grayscale), feed? (mm/min; 0: the \
         tool's own), overscan? (mm, 0 to 100), both_ways? (bool), skip_white? (bool)",
    ),
    CommandSpec::new(toolpaths::PRISM, "Prism", solidcraft_engine::checked!("routing.toolpath.prism", toolpaths::run_prism))
        .icon("routing_prism")
        .contract(&TOOLPATH_PRISM_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a prism toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); `profiles` sources, a V-bit; \
             kind fields: height? (mm >= 0; 0: each shape peaks at the surface), direction? (climb|conventional), step? (mm >= 0.01), start_depth? (mm >= 0), order?",
        ),
    CommandSpec::new(
        toolpaths::QUICK_ENGRAVE,
        "Quick Engrave",
        solidcraft_engine::checked!("routing.toolpath.quick_engrave", toolpaths::run_quick_engrave),
    )
    .icon("routing_quick_engrave")
    .contract(&TOOLPATH_QUICK_ENGRAVE_CONTRACT)
    .output(output_schema_for::<ToolpathSaved>)
    .params(
        "a quick-engrave toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); sources picking the \
             lines to follow (a `profiles` source with no loops: every line of the sketch; loops or a `curves` source: those \
             curves), a V-bit or end mill; kind fields: depth? (mm > 0), fill? (none|offset|raster|cross_hatch: fills the closed \
             shapes among the lines; cross_hatch adds a second set of lines at 90 degrees), fill_stepover? (0.05..1 of the cut's \
             width; rows at least 0.01 mm apart), raster_angle_deg?, pass_count? (1..50: over the whole pattern that many times, \
             at the same depth), nose_cone? (bool: the cutter in a nose cone, standing `depth` out of it), diamond_drag? (bool: a spring-loaded \
             diamond V-bit scratching the lines with the spindle off; its tip diameter is the line's width; no fill, `depth` not read), \
             drag_pressure? (0.05..5 mm: how far the tip goes below the top, the spring's pre-load; default 0.5), step? (mm >= 0.01), start_depth? (mm >= 0), order?",
    ),
    CommandSpec::new(toolpaths::FLUTING, "Fluting", solidcraft_engine::checked!("routing.toolpath.fluting", toolpaths::run_fluting))
        .icon("routing_fluting")
        .contract(&TOOLPATH_FLUTING_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a fluting toolpath, created or updated -> toolpath (as routing.toolpath.profile returns); sources picking lines as \
             for quick engrave (only open lines are fluted), a ball nose, V-bit or end mill; kind fields: depth? (mm > 0), ramp? \
             (full|start|end|both), ramp_length? (mm >= 0; 0: half the line), ramp_by? \
             (length|percent; default length), ramp_pct? (0 < % <= 100 of each line's length, when ramp_by is percent; default \
             25), smooth?, step? (mm >= 0.01), start_depth? (mm >= 0), order?",
        ),
    CommandSpec::new(export::EXPORT_GCODE, "Export G-code", solidcraft_engine::checked!("routing.export_gcode", export::run_export_gcode))
        .noundo()
        .icon("routing_export_gcode")
        .contract(&EXPORT_GCODE_CONTRACT)
        .output(output_schema_for::<solidcraft_engine::schema::routing::GcodeExport>)
        .params(
            "path? (a folder, or a path ending .zip; absent: the files' text is returned), toolpaths? ([ids or names]; absent: \
             all), files? (toolpath|tool|job; default toolpath), numbered? (default true), name? (the job file's name; default \
             the design's), hold_serious? (true: with a serious warning nothing is written and the reply has held) -> {path?, copy?, \
             files: [{name, holds, bytes, gcode?}], warnings, serious, held?}: a file already there is never replaced, the \
             export is written as \"<name> copy <copy>\" beside it; each toolpath computed from its sources \
             as they are now (a result kept for those very inputs answers without computing), its tools at the job material's feeds (else those of the material it cuts like, with a warning; a \
             tool with neither is refused), placed at the Job Setup's X0 Y0 and Z0, written for the \
             CNC Setup's controller; a toolpath or tool file is named \"<job> - [<number> ]<toolpaths>\" (the job's name: \
             `name`, else the design's, its first 60 characters in these files), one for the job \"<job>\"; a double-sided job writes side 1's files, then side \
             2's (\"<job> - side 2 - …\"); needs a Job \
             Setup; the design is unchanged",
        ),
    CommandSpec::new(manage::RENAME, "Rename Toolpath", solidcraft_engine::checked!("routing.toolpath.rename", manage::run_rename))
        .icon("routing_toolpath_rename")
        .contract(&RENAME_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params("toolpath (id or name), name (no other toolpath's, any case) -> toolpath: its entry as routing.list gives it"),
    CommandSpec::new(manage::ENABLE, "Turn Toolpath On or Off", solidcraft_engine::checked!("routing.toolpath.enable", manage::run_enable))
        .icon("routing_toolpath_enable")
        .contract(&ENABLE_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "toolpath (id or name), enabled (true: exported; false: left out of the export, still in the design and computed) \
             -> toolpath: its entry as routing.list gives it",
        ),
    CommandSpec::new(
        manage::UPDATE_TOOLS,
        "Update Tools",
        solidcraft_engine::checked!("routing.toolpath.update_tools", manage::run_update_tools),
    )
    .icon("routing_toolpath_update_tools")
    .contract(&UPDATE_TOOLS_CONTRACT)
    .output(output_schema_for::<ToolpathSaved>)
    .params(
        "toolpath (id or name): each of its tools whose shape in the design has changed since the toolpath was made (routing.list's \
         tool_changed) is taken from the design again, shape and cutting data -> toolpath: its entry as routing.list gives it",
    ),
    CommandSpec::new(manage::MOVE, "Move Toolpath", solidcraft_engine::checked!("routing.toolpath.move", manage::run_move))
        .icon("routing_toolpath_move")
        .contract(&MOVE_CONTRACT)
        .output(output_schema_for::<solidcraft_engine::schema::routing::ToolpathList>)
        .params("toolpath (id or name), to (its new place in the cutting order: 0 is first) -> toolpaths: the job's, in cutting order"),
    CommandSpec::new(manage::REORDER, "Reorder Toolpaths", solidcraft_engine::checked!("routing.toolpath.reorder", manage::run_reorder))
        .icon("routing_toolpath_reorder")
        .contract(&REORDER_CONTRACT)
        .output(output_schema_for::<solidcraft_engine::schema::routing::ToolpathList>)
        .params(
            "toolpaths (ids or names, each once), before? (id or name, not one of them; absent: the end) -> toolpaths: the job's, in \
             cutting order, those listed moved together before `before` in the order they had",
        ),
    CommandSpec::new(manage::DUPLICATE, "Duplicate Toolpath", solidcraft_engine::checked!("routing.toolpath.duplicate", manage::run_duplicate))
        .icon("routing_toolpath_duplicate")
        .contract(&DUPLICATE_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "toolpath (id or name), name? (no other toolpath's, any case; absent: the next free name of its kind) -> toolpath: \
             the copy's entry as routing.list gives it: the same kind, parameters, sources and side, turned on, placed right \
             after the original in the cutting order; up to date when the original's result is kept",
        ),
    CommandSpec::new(manage::MERGE, "Merge Toolpaths", solidcraft_engine::checked!("routing.toolpath.merge", manage::run_merge))
        .icon("routing_toolpath_merge")
        .contract(&MERGE_CONTRACT)
        .output(output_schema_for::<solidcraft_engine::schema::routing::ToolpathMerged>)
        .params(
            "toolpaths ([ids or names], two or more: all of one tool, on one side, in no other merge), name?, order? \
             (listed|shortest; default listed: one after another; shortest: the nearest piece next, but never before one listed \
             earlier that cuts in the same place), id? (a merge to change, by id or name; the fields left out stay) -> merge {id, \
             name, toolpaths, order, why?}, toolpaths: the export cuts them in one go with no tool change, at the first one's \
             place, in a file of the merge's name; each stays a toolpath with its own settings",
        ),
    CommandSpec::new(manage::UNMERGE, "Take Merged Toolpaths Apart", solidcraft_engine::checked!("routing.toolpath.unmerge", manage::run_unmerge))
        .icon("routing_toolpath_unmerge")
        .contract(&UNMERGE_CONTRACT)
        .output(output_schema_for::<solidcraft_engine::schema::routing::ToolpathList>)
        .params("merge (id or name) -> toolpaths: the job's, in cutting order, cut one by one again"),
    CommandSpec::new(manage::DELETE, "Delete Toolpath", solidcraft_engine::checked!("routing.toolpath.delete", manage::run_delete))
        .icon("routing_toolpath_delete")
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<solidcraft_engine::schema::routing::ToolpathList>)
        .params("toolpath (id or name) -> toolpaths: the job's left, in cutting order; the sketches it cut stay"),
    CommandSpec::new(
        regenerate::REGENERATE,
        "Regenerate Toolpaths",
        solidcraft_engine::checked!("routing.toolpath.regenerate", regenerate::run_regenerate),
    )
    .icon("routing_regenerate")
    .contract(&REGENERATE_CONTRACT)
    .output(output_schema_for::<solidcraft_engine::schema::routing::RegenerateResult>)
    .params(
        "toolpath? (id or name; absent: all), wait? (default false: compute in the background), cancel? (stop the one \
             under way), missing? (only those up to date with no computed moves here, as in a design just opened) -> {queued, up_to_date, skipped, adopted, discarded, failed: [{id, name, why?}], running, cancelled}: first \
             adopts the finished regeneration (a result whose toolpath's inputs still match is kept and its fingerprint written, \
             no undo step; one from changed inputs is discarded), then computes the stale and never-computed toolpaths on a \
             snapshot of the design; skips those that need attention; with wait, computes in place and adopts in the same call",
    )
    .noundo(),
    CommandSpec::new(
        regenerate::ADOPT,
        "Regenerate Toolpaths",
        solidcraft_engine::checked!("routing.toolpath.adopt", regenerate::run_adopt),
    )
    .icon("routing_regenerate")
    .contract(&ADOPT_CONTRACT)
    .output(output_schema_for::<solidcraft_engine::schema::routing::RegenerateResult>)
    .params(
        "-> {queued, up_to_date, skipped, adopted, discarded, failed: [{id, name, why?}], running, cancelled}: adopts the \
             finished background regeneration — each result whose toolpath's inputs still match is kept and its fingerprint \
             written into the design (no undo step: Redo stays), one from changed inputs is \
             discarded, a failure is reported — and nothing while one is still under way. The window's per-frame tick drives \
             it; scripts and tests may call it instead of a second regenerate",
    )
    .noundo(),
    CommandSpec::new(toolpaths::PLACES, "Places on Curves", solidcraft_engine::checked!("routing.toolpath.places", toolpaths::run_places))
        .icon("routing_toolpath_paths")
        .contract(&TOOLPATH_PLACES_CONTRACT)
        .output(output_schema_for::<solidcraft_engine::schema::routing::PlacesResult>)
        .params(
            "sources (`profiles` or `curves`, as a toolpath takes them) and one of near ([x, y], mm, seen from above: the nearest \
             place on them), count and/or spacing (evenly round each outline: so many, or one about every so many mm), crossing (a \
             `curves` or `profiles` source: where those drawn lines cross them) -> places: [{sketch, curve, at (the share of the \
             curve's length), x, y}], to give as a toolpath's start_points or tab_points; nothing is saved",
        )
        .read_only(),
    CommandSpec::new(toolpaths::SELECT, "Select Shapes", solidcraft_engine::checked!("routing.toolpath.select", toolpaths::run_select))
        .icon("routing_toolpath_paths")
        .contract(&TOOLPATH_SELECT_CONTRACT)
        .output(output_schema_for::<solidcraft_engine::schema::routing::SelectResult>)
        .params(
            "sketches? (feature ids: a sketch is a layer; absent: every sketch flat on the material's top), shapes? \
             (closed|open|any), min_size?/max_size? (mm: the longer side of each shape's box seen from above; 0: no limit) -> \
             sources (a `profiles` source a sketch picking its closed shapes, a `curves` source picking its open curves; more of either past the most one may pick), \
             shapes (how many); give the sources to a toolpath; nothing is saved",
        )
        .read_only(),
    CommandSpec::new(toolpaths::TEMPLATE_SAVE, "Save Toolpath Template", solidcraft_engine::checked!("routing.template.save", toolpaths::run_template_save))
        .icon("routing_toolpath_paths")
        .contract(&TEMPLATE_SAVE_CONTRACT)
        .output(output_schema_for::<solidcraft_engine::schema::routing::TemplateSaved>)
        .params(
            "toolpaths? (ids or names; absent: every toolpath) -> template: the toolpaths' names, sides, settings and tools, \
             without sources or places picked on the design's curves, to keep as a file and load into another design; nothing \
             is saved",
        )
        .read_only(),
    CommandSpec::new(toolpaths::TEMPLATE_LOAD, "Load Toolpath Template", solidcraft_engine::checked!("routing.template.load", toolpaths::run_template_load))
        .icon("routing_toolpath_paths")
        .contract(&TEMPLATE_LOAD_CONTRACT)
        .output(output_schema_for::<solidcraft_engine::schema::routing::TemplateLoaded>)
        .params(
            "template (as routing.template.save gave it), sources (what every one of its toolpaths cuts) -> toolpaths: every \
             toolpath made, in one undo step, or none; warnings: the design's tools that are another shape than the template's; each tool is the design's tool the template's came from (its library \
             entry, else its name) with the job's cutting data, and a template naming a tool the design lacks is refused with \
             the tools to add; a name the job has already is made fresh",
        ),
    CommandSpec::new(toolpaths::PATHS, "Toolpath Paths", solidcraft_engine::checked!("routing.toolpath.paths", toolpaths::run_paths))
        .icon("routing_toolpath_paths")
        .contract(&TOOLPATH_PATHS_CONTRACT)
        .output(output_schema_for::<ToolpathPaths>)
        .params(
            "toolpath (the toolpath's id or name) -> toolpath, name, ops: [{name, tool, tool_kind, diameter, passes: [{moves: \
             [{to: [x, y, z], rapid}]}], dwell_s, warnings}], deepest (mm below Z0), cut_length (mm), checks, serious; computed now \
             from the toolpath's sources where they lie seen from above (Z0 on the material's top face; side 2 shown where \
             it was drawn); nothing is saved, \
             the design is unchanged after the call; refused when a source is not found or the cut computes more than \
             250,000 moves in all",
        )
        .read_only(),
    CommandSpec::new(tools::ADD, "New Tool", solidcraft_engine::checked!("routing.tool.add", tools::run_add))
        .icon("routing_tool_add")
        .contract(&TOOL_ADD_CONTRACT)
        .output(output_schema_for::<ToolResult>)
        .params(TOOL_FIELDS_HELP),
    CommandSpec::new(tools::EDIT, "Edit Tool", solidcraft_engine::checked!("routing.tool.edit", tools::run_edit))
        .icon("routing_tool_edit")
        .contract(&TOOL_EDIT_CONTRACT)
        .output(output_schema_for::<ToolResult>)
        .params(
            "tool (the design tool's id, name or number on the job's machine) and the fields to write, as routing.tool.add takes them; \
             the rest stay; `material` says whose cutting data is written (default the job's) and needs some with it; the first cutting data for a material is given whole (feed, plunge_feed, rpm, pass_depth; a laser's \
             feed, power_pct, passes) -> tool (its id), tools",
        ),
    CommandSpec::new(tools::COPY, "Copy Tool", solidcraft_engine::checked!("routing.tool.copy", tools::run_copy))
        .icon("routing_tool_copy")
        .contract(&TOOL_COPY_CONTRACT)
        .output(output_schema_for::<ToolResult>)
        .params(
            "tool (id, name or number), name? (default: the tool's name and \"copy\") -> tool (the copy's id), tools; the copy gets \
             the next free number on the job's machine (its numbers on other machines are the original's and are not copied) and \
             is placed after the tool",
        ),
    CommandSpec::new(tools::DELETE, "Delete Tool", solidcraft_engine::checked!("routing.tool.delete", tools::run_delete))
        .icon("routing_tool_delete")
        .contract(&TOOL_DELETE_CONTRACT)
        .output(output_schema_for::<ToolResult>)
        .params("tool (id, name or number) -> tool: null, tools; toolpaths keep their own copy of the tool they cut with"),
    CommandSpec::new(libraries::OPEN, "Open Tool Library", solidcraft_engine::checked!("routing.library.open", libraries::run_open))
        .icon("routing_library_open")
        .contract(&LIBRARY_OPEN_CONTRACT)
        .output(output_schema_for::<LibraryOpened>)
        .params(
            "name? (a library in the tool library folder; default: the design's) -> library, file, tools (copied), kept (the \
             design's own tools the library does not hold), materials, machines; copies the library's tools into the design (same id: \
             replaced) and makes it the design's library",
        ),
    CommandSpec::new(libraries::SAVE, "Save Tool Library", solidcraft_engine::checked!("routing.library.save", libraries::run_save))
        .icon("routing_library_save")
        .contract(&LIBRARY_SAVE_CONTRACT)
        .output(output_schema_for::<LibrarySaved>)
        .params(
            "name? (default: the design's library; made when the folder has none), replace? ([tool id]: the library's tools to \
             write over) -> library, file, added, updated, differ: [{id, name, held_name, parts}] (the library's own, kept: name \
             them in `replace` to write over them), tools; writes the design's new tools to the library's \"My tools\" group and \
             leaves the design unchanged",
        )
        .noundo(),
    CommandSpec::new(libraries::NEW, "New Tool Library", solidcraft_engine::checked!("routing.library.new", libraries::run_new))
        .icon("routing_library_new")
        .contract(&LIBRARY_NEW_CONTRACT)
        .output(output_schema_for::<LibraryOpened>)
        .params(
            "name (1-64 letters, digits, spaces, - _ .; not one the folder has), starter? (default true: common router bits with \
             cutting data; false: empty) -> as routing.library.open; the design then uses it",
        ),
    CommandSpec::new(libraries::IMPORT, "Import Tool Library", solidcraft_engine::checked!("routing.library.import", libraries::run_import))
        .icon("routing_library_import")
        .contract(&LIBRARY_IMPORT_CONTRACT)
        .output(output_schema_for::<LibraryOpened>)
        .params(
            "path (a .json tool library file), name? (default: the file's name) -> as routing.library.open; copies the file into \
             the tool library folder (refused when a different library of that name is there) and the design then uses it",
        ),
    CommandSpec::new(libraries::LIST, "Tools", solidcraft_engine::checked!("routing.library.list", libraries::run_list))
        .icon("routing_library_list")
        .contract(&LIBRARY_LIST_CONTRACT)
        .output(output_schema_for::<LibraryListed>)
        .params(
            "library? (one whose tools to give) -> folder, libraries: [{name, tools (count, null when unreadable), error?}], \
             library_tools (its tools, as routing.list gives the design's, or null), design_library, \
             starter_error (why the starter library could not be written, or null); the first library command makes the folder \
             with the \"Starter tools\" library in it",
        )
        .read_only(),
    CommandSpec::new(materials::LIST, "Materials", solidcraft_engine::checked!("routing.material.list", materials::run_list))
        .icon("routing_material_list")
        .contract(&MATERIAL_LIST_CONTRACT)
        .output(output_schema_for::<MaterialListed>)
        .params("no parameters -> file, materials: [{id, name, category, other_names, thicknesses, notes, warning, laser, cuts_like}], design_material, starter_error (why the file could not be made, or null); the first call makes the user's material database with the starter materials in it")
        .read_only(),
    CommandSpec::new(materials::ADD, "New Material", solidcraft_engine::checked!("routing.material.add", materials::run_add))
        .icon("routing_material_add")
        .contract(&MATERIAL_ADD_CONTRACT)
        .output(output_schema_for::<MaterialResult>)
        .params("name (no other material's), category? (wood|plastic|metal|foam|composite|other), other_names? ([names]), thicknesses? ([mm > 0]), notes?, warning?, laser? (unknown|yes|no), cuts_like? (a material whose cutting data serves when a tool has none for this one; empty clears) -> material (its id), materials; adds it to the user's material database, not the design")
        .noundo(),
    CommandSpec::new(materials::EDIT, "Edit Material", solidcraft_engine::checked!("routing.material.edit", materials::run_edit))
        .icon("routing_material_edit")
        .contract(&MATERIAL_EDIT_CONTRACT)
        .output(output_schema_for::<MaterialResult>)
        .params("material (id or any of its names), name?, category? (wood|plastic|metal|foam|composite|other), other_names? ([names]), thicknesses? ([mm > 0]), notes?, warning?, laser? (unknown|yes|no), cuts_like? (a material whose cutting data serves when a tool has none for this one; empty clears) -> material, materials; a design keeps its copy of its material until its job is given the material again")
        .noundo(),
    CommandSpec::new(materials::COPY, "Copy Material", solidcraft_engine::checked!("routing.material.copy", materials::run_copy))
        .icon("routing_material_copy")
        .contract(&MATERIAL_COPY_CONTRACT)
        .output(output_schema_for::<MaterialResult>)
        .params("material (id or any of its names), name? (default: the material's name and \"copy\") -> material (the copy's id), materials; the copy has none of the other names")
        .noundo(),
    CommandSpec::new(materials::DELETE, "Delete Material", solidcraft_engine::checked!("routing.material.delete", materials::run_delete))
        .icon("routing_material_delete")
        .contract(&MATERIAL_DELETE_CONTRACT)
        .output(output_schema_for::<MaterialResult>)
        .params("material (id or any of its names) -> material: null, unlinked (the materials that cut like it, which now name none), materials; designs and tools keep what they hold")
        .noundo(),
    CommandSpec::new(materials::IMPORT, "Import Materials", solidcraft_engine::checked!("routing.material.import", materials::run_import))
        .icon("routing_material_import")
        .contract(&MATERIAL_IMPORT_CONTRACT)
        .output(output_schema_for::<MaterialsImported>)
        .params("path (a .json material database file) -> added, skipped: [{name, held_by}] (another material has one of its names), kept (already in the database by id and different in the file: left as they are), unlinked (added, but the material it cuts like was left out, so it names none), materials; adds the file's materials to the user's material database, not the design, and changes none it has")
        .noundo(),
    CommandSpec::new(materials::RESTORE, "Restore Starter Materials", solidcraft_engine::checked!("routing.material.restore_starters", materials::run_restore))
        .icon("routing_material_restore")
        .contract(&MATERIAL_LIST_CONTRACT)
        .output(output_schema_for::<MaterialsRestored>)
        .params("no parameters -> added, skipped: [{name, held_by}] (another material has one of its names), materials; adds the starter materials the database lacks and changes none it has")
        .noundo(),
    CommandSpec::new(machines::LIST, "Machines", solidcraft_engine::checked!("routing.machine.list", machines::run_list))
        .icon("routing_machine_list")
        .contract(&MACHINE_LIST_CONTRACT)
        .output(output_schema_for::<MachineListed>)
        .params("no parameters -> file, machines: [{id, name, notes, spindle, laser, dialect, units, tool_change, spindle_start, spindle_delay_s, safe_z, plunge_gap, home_x, home_y, home_z, return_home, change_spot, change_spot_x, change_spot_y, laser_setup: {s_max, dynamic_power, enable_steppers, air_assist_codes, return_home}, travel_x, travel_y, travel_z, max_rpm, max_feed, drill_bank: {spindles, spacing, direction, offset_x, offset_y} or null, rotary: {word, max_speed} or null, library}], design_machine, starter_error (why the file could not be made, or null); the first call makes the user's machine library with the starter machines in it")
        .read_only(),
    CommandSpec::new(machines::ADD, "New Machine", solidcraft_engine::checked!("routing.machine.add", machines::run_add))
        .icon("routing_machine_add")
        .contract(&MACHINE_ADD_CONTRACT)
        .output(output_schema_for::<MachineResult>)
        .params("name (no other machine's), id? (keep a machine a design holds under the id it links by; refused when another machine has it; default a new one), notes?, spindle? (bool: it has a router's spindle), laser? (bool: it has a laser — a machine has one, the other or both), dialect? (grbl|mach|masso|linux_cnc|marlin), units? (mm|inch; null: the job's units), tool_change? (pause|m6), spindle_start? (pause|wait|none; null: follows the wait), spindle_delay_s? (0..600), safe_z? (the clearance Z1, mm > 0), plunge_gap? (the plunge Z2, mm >= 0, not above Z1; null: plunges from the clearance), home_x?, home_y?, home_z? (mm > 0), return_home?, change_spot? (go to a spot on the material no toolpath cuts before a tool change; default on), change_spot_x?/change_spot_y? (mm in from the material's front-left corner, 0 or more; default 25.4), laser_setup? (the laser's settings: s_max 1..100000, dynamic_power, enable_steppers, air_assist_codes, return_home; null: the defaults), travel_x?, travel_y?, travel_z? (mm > 0; null: no limit), max_rpm?, max_feed? (above 0; null: no limit), drill_bank? (a head of several drills that go down together: spindles 2..32, spacing mm, direction x_plus|x_minus|y_plus|y_minus: where the others stand from the first, offset_x, offset_y: the first from the router's spindle, mm; null: none), rotary? (an axis along X the work turns on: word a|b, max_speed degrees a minute, 0: not known; null: none), library? (a tool library's file name, which several machines may share; empty clears) -> machine (its id), machines; adds it to the user's machine library, not the design")
        .noundo(),
    CommandSpec::new(machines::EDIT, "Edit Machine", solidcraft_engine::checked!("routing.machine.edit", machines::run_edit))
        .icon("routing_machine_edit")
        .contract(&MACHINE_EDIT_CONTRACT)
        .output(output_schema_for::<MachineResult>)
        .params("machine (id or name, any case) and the fields to write, as routing.machine.add takes them; the rest stay -> machine (its id), machines; a design keeps the settings it picked until its job picks the machine again")
        .noundo(),
    CommandSpec::new(machines::COPY, "Copy Machine", solidcraft_engine::checked!("routing.machine.copy", machines::run_copy))
        .icon("routing_machine_copy")
        .contract(&MACHINE_COPY_CONTRACT)
        .output(output_schema_for::<MachineResult>)
        .params("machine (id or name, any case), name? (default: the machine's name and \"copy\") -> machine (the copy's id), machines; the copy keeps the tool library it points at")
        .noundo(),
    CommandSpec::new(machines::DELETE, "Delete Machine", solidcraft_engine::checked!("routing.machine.delete", machines::run_delete))
        .icon("routing_machine_delete")
        .contract(&MACHINE_DELETE_CONTRACT)
        .output(output_schema_for::<MachineResult>)
        .params("machine (id or name, any case) -> machine: null, machines; designs keep the settings they picked")
        .noundo(),
    CommandSpec::new(machines::IMPORT, "Import Machines", solidcraft_engine::checked!("routing.machine.import", machines::run_import))
        .icon("routing_machine_import")
        .contract(&MACHINE_IMPORT_CONTRACT)
        .output(output_schema_for::<MachinesImported>)
        .params("path (a .json machines file, as routing.machine.export writes), replace? ([machine id]: the library's machines to write over) -> added, updated (replaced), differ: [{id, name, held_name}] (the library's own, kept: name them in `replace` to write over them), skipped: [{name, held_by}] (another machine has its name), machines; a newer or broken file is refused and nothing is written; designs keep the settings they picked")
        .noundo(),
    CommandSpec::new(machines::EXPORT, "Export Machines", solidcraft_engine::checked!("routing.machine.export", machines::run_export))
        .icon("routing_machine_export")
        .contract(&MACHINE_EXPORT_CONTRACT)
        .output(output_schema_for::<MachinesExported>)
        .params("path (the .json file to write), machines? ([id or name, any case]; default every machine) -> path, machines (the names written); a machines file routing.machine.import reads back, to move machines to another computer")
        .noundo(),
    CommandSpec::new(machines::RESTORE, "Restore Starter Machines", solidcraft_engine::checked!("routing.machine.restore_starters", machines::run_restore))
        .icon("routing_machine_restore")
        .contract(&MACHINE_LIST_CONTRACT)
        .output(output_schema_for::<MachinesRestored>)
        .params("no parameters -> added, skipped: [{name, held_by}] (another machine has its name), machines; adds the starter machines the library lacks and changes none it has")
        .noundo(),
    CommandSpec::new(toolpaths::MOULDING, "Molding", solidcraft_engine::checked!("routing.toolpath.moulding", toolpaths::run_moulding))
        .icon("routing_moulding")
        .contract(&TOOLPATH_MOULDING_CONTRACT)
        .output(output_schema_for::<ToolpathSaved>)
        .params(
            "a molding, created or updated -> toolpath (as routing.toolpath.profile returns); `profiles` and/or `curves` sources: \
             the rails the section runs along (shapes picked from one sketch that touch: the outline they make together; curves: as picked); a ball nose or tapered ball nose finishes; kind fields: section_sketch (a sketch \
             feature's id: its one open line is the section, x away from the rail, y up, its top the material's top; required to \
             compute), rough_tool? (an end mill or ball nose; null: none), side? (outside|inside: of a closed rail; right|left of \
             an open one), stepover? (0..1 of the finishing tool's diameter; default 0.1), allowance? (mm >= 0; default 0.3), \
             resolution? (mm >= 0; 0: chosen), step? (mm > 0), start_depth? (mm >= 0); side 1 only",
        ),
];

/// What `routing.tool.add` takes; `.edit` takes the same.
const TOOL_FIELDS_HELP: &str = "every field optional -> tool (the new tool's id), tools (the design's tools); name? (unique; \
     default \"New tool\", \"New tool 2\", ...), notes?, kind? (end_mill|ball_nose|bull_nose|tapered_ball_nose|v_bit|drill|\
     thread_mill|laser|keyhole|drag_knife; default end_mill), units? (mm|in, display only), sizes in mm: diameter? (> 0), angle_deg? (0..180), \
     tip_diameter?/tip_radius?/corner_radius?/neck_diameter?/blade_offset?/flute_length? (>= 0; a keyhole bit: a neck narrower than its head, and its head height as flute_length; a drag knife: a blade_offset above 0, and rpm 0), flutes? (1..64), number? (1..9999 on the job's machine, \
     unique; default the next free); cutting data for the job's machine and material? (a material's name; default the job's): pass_depth? (mm > 0), stepover? \
     (0.05..0.95 of the diameter), rpm?, feed?, plunge_feed? (mm/min > 0), power_pct? (0..100), passes? (1..100), air_assist?; \
     without them the tool has no cutting data and G-code export refuses it; a material's first are given whole, as for \
     routing.tool.edit; an edit that makes a cutter with data a laser must give power_pct";

/// The material's name: `routing.job_setup` reads it, but it is not a Job Setup field. It belongs to
/// the setup beside the job, and a call that gives only the name writes it apart.
const JOB_NAME_KEY: &str = "material_name";
/// The CNC Setup's name, not one of its fields.
const MACHINE_NAME_KEY: &str = "machine_name";
/// The laser's settings: written apart from the rest of the CNC Setup.
const MACHINE_LASER_KEY: &str = "laser";

/// Whether the call gives a key any value other than null: absent and null both read as "not
/// given".
fn given(p: &Value, key: &str) -> bool {
    p.get(key).is_some_and(|v| !v.is_null())
}

/// Whether the call gives `cmd` any field besides those in `apart`: absent and null both read as
/// "not given", so a call that gives none reads the design.
fn fields_given(p: &Value, cmd: &str, apart: &[&str]) -> bool {
    known_fields(cmd).iter().any(|k| !apart.contains(&k.as_str()) && given(p, k))
}

/// The fields a command takes, as its contract declares them: the one list of them.
fn known_fields(cmd: &str) -> Arc<BTreeSet<String>> {
    COMMANDS.iter().find(|spec| spec.id == cmd).and_then(|spec| spec.contract).map(|contract| contract.allowed_keys()).unwrap_or_default()
}

/// Refuse a call that gives a key the command does not know, naming it and listing the fields the
/// command does take, at every check level. The read-or-write shape would otherwise let a typo
/// (`{"widht": 600}`) read as a successful write. An empty call still reads.
fn reject_unknown_fields(p: &Value, cmd: &str) -> Result<()> {
    let Some(obj) = p.as_object() else {
        return Ok(());
    };
    let fields = known_fields(cmd);
    let unknown: Vec<String> = obj.keys().filter(|k| !fields.contains(*k)).map(|k| format!("`{k}`")).collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let what = if unknown.len() == 1 { "field" } else { "fields" };
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    Err(bad(cmd, format!("unknown {what} {}; fields: {}", unknown.join(", "), fields.join(", "))))
}

/// A numeric parameter: absent or null reads as "not given"; a present value that is not a number
/// is refused as one, and a number outside the engine's bound (`params::finite`: below 1e9 in size)
/// is refused as out of range — the two are different mistakes, and the message says which.
fn opt_num(p: &Value, key: &str, cmd: &str) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            None => Err(bad(cmd, format!("`{key}` must be a number"))),
            Some(x) if !x.is_finite() => Err(bad(cmd, format!("`{key}` must be a finite number"))),
            Some(_) => num(p, key).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` is out of range; it must be below 1e9 in size"))),
        },
    }
}

/// A boolean parameter, read like [`opt_num`].
fn opt_bool(p: &Value, key: &str, cmd: &str) -> Result<Option<bool>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => bool_(p, key).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be true or false"))),
    }
}

/// A whole number from `min` to `max`, read like [`opt_num`].
fn opt_count(p: &Value, key: &str, cmd: &str, min: u32, max: u32) -> Result<Option<u32>> {
    let Some(v) = opt_num(p, key, cmd)? else {
        return Ok(None);
    };
    if v.fract() != 0.0 || v < f64::from(min) || v > f64::from(max) {
        return Err(bad(cmd, format!("`{key}` must be a whole number from {min} to {max}")));
    }
    // In range and whole, so the conversion is exact.
    Ok(Some(v as u32))
}

/// The call's `replace`: the ids of what may be written over in the user's library.
fn ids_to_replace(p: &Value, cmd: &str) -> Result<Vec<String>> {
    let refuse = || bad(cmd, "`replace` lists ids: strings");
    match p.get("replace") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(ids)) => ids.iter().map(|id| id.as_str().map(str::to_string).ok_or_else(refuse)).collect(),
        Some(_) => Err(refuse()),
    }
}

/// A string parameter, read like [`opt_num`].
fn opt_str(p: &Value, key: &str, cmd: &str) -> Result<Option<String>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => str_(p, key).map(str::to_string).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a string"))),
    }
}

/// An enum parameter, read like [`opt_num`]: the contract's variants are the model's own, so a
/// value the model does not take is refused with serde's list of what it does.
fn opt_enum<T: serde::de::DeserializeOwned>(p: &Value, key: &str, cmd: &str) -> Result<Option<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| bad(cmd, format!("`{key}`: {e}"))),
    }
}

/// A parameter of a field that may be unset, read like [`opt_num`] but telling the three states
/// apart: absent is "not given" (`None`), an explicit `null` is "clear it" (`Some(None)`), and a
/// value is the value (`Some(Some(x))`). A machine's unsettable fields — the travel limits,
/// `max_rpm`, `max_feed`, `plunge_gap`, `spindle_start` and `units` — read it, so a value typed
/// once can be put back to unset: `laser_setup: null` already put the laser's settings back this
/// way, and a wrong limit left set would warn on every export for good. The value case refuses a
/// value the plain readers would refuse, with the same words.
fn clearable_num(p: &Value, key: &str, cmd: &str) -> Result<Option<Option<f64>>> {
    match p.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(_) => opt_num(p, key, cmd).map(Some),
    }
}

/// A parameter of a field that may be unset, read like [`clearable_num`].
fn clearable_enum<T: serde::de::DeserializeOwned>(p: &Value, key: &str, cmd: &str) -> Result<Option<Option<T>>> {
    match p.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(_) => opt_enum::<T>(p, key, cmd).map(Some),
    }
}

/// A setup name as given: absent keeps the name the design holds; a given string is stored
/// trimmed, and an empty or whitespace-only string clears it.
fn setup_name(given: Option<String>, held: Option<String>) -> Option<String> {
    match given {
        None => held,
        Some(name) => {
            let trimmed = name.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    }
}

/// Give the job its material: the name, and when the call named it the material database's entry
/// for it. A name the database doesn't have (a design from another computer) keeps the entry the
/// design holds while the name stays the same.
fn set_material(setup: &mut solidcraft_feature_routing::Setup, name: Option<String>, named: bool) {
    if named {
        let entry = name.as_deref().and_then(materials::for_job);
        if entry.is_some() || name != setup.material_name {
            setup.material = entry;
        }
    }
    setup.material_name = name;
}

fn run_job_setup(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, JOB_SETUP)?;
    if !fields_given(p, JOB_SETUP, &[]) {
        return job_setup_result(s, JOB_SETUP);
    }
    // The name is the setup's, not the job's: a call that gives no Job Setup field but the name
    // writes the name alone and leaves `setup.job` as it is, `None` included — a default Job Setup
    // invented for a name would get an export past its Job Setup check, on stock nobody set.
    if !fields_given(p, JOB_SETUP, &[JOB_NAME_KEY]) {
        let material = setup_name(opt_str(p, JOB_NAME_KEY, JOB_SETUP)?, s.doc.routing.as_ref().and_then(|r| r.setup.material_name.clone()));
        // Clearing a name the design does not hold changes nothing; no section is opened for it.
        if material.is_some() || s.doc.routing.is_some() {
            let doc = Arc::make_mut(&mut s.doc);
            set_material(&mut doc.routing.get_or_insert_with(RoutingJob::default).setup, material, given(p, JOB_NAME_KEY));
        }
        return job_setup_result(s, JOB_SETUP);
    }
    // A new job has no size set: its material is the part's box. A size or a position given is the
    // user's and is kept.
    let held = s.doc.routing.as_ref().and_then(|r| r.setup.job);
    let mut job = held.unwrap_or(JobSetup { fit_to_part: Some(true), ..JobSetup::default() });
    let fit = opt_bool(p, "fit_to_part", JOB_SETUP)?;
    let boxed = ["width", "height", "x", "y"].iter().any(|k| given(p, k));
    if fit == Some(true) && boxed {
        return Err(bad(JOB_SETUP, "`fit_to_part` works the material's size and position out: give it, or `width`, `height`, `x` and `y`, not both"));
    }
    if fit == Some(true) {
        job.fit_to_part = fit;
    } else if boxed || fit == Some(false) {
        // From the box the material is now, so giving one number leaves the others.
        if let Some(now) = placed_job(s).filter(|_| job.fitted()) {
            (job.width, job.height, job.x, job.y) = (now.width, now.height, now.x, now.y);
        }
        job.fit_to_part = Some(false);
    }
    if let Some(v) = opt_num(p, "width", JOB_SETUP)? {
        job.width = v;
    }
    if let Some(v) = opt_num(p, "height", JOB_SETUP)? {
        job.height = v;
    }
    if let Some(v) = opt_num(p, "thickness", JOB_SETUP)? {
        job.thickness = v;
    }
    if let Some(v) = opt_num(p, "x", JOB_SETUP)? {
        job.x = v;
    }
    if let Some(v) = opt_num(p, "y", JOB_SETUP)? {
        job.y = v;
    }
    if let Some(v) = opt_num(p, "offset_x", JOB_SETUP)? {
        job.offset_x = v;
    }
    if let Some(v) = opt_num(p, "offset_y", JOB_SETUP)? {
        job.offset_y = v;
    }
    if let Some(v) = opt_num(p, "model_gap", JOB_SETUP)? {
        job.model_gap = Some(v);
    }
    if let Some(v) = opt_bool(p, "use_offset", JOB_SETUP)? {
        job.use_offset = v;
    }
    if let Some(v) = opt_bool(p, "zero_same_side", JOB_SETUP)? {
        job.zero_same_side = v;
    }
    if let Some(v) = opt_enum(p, "job_type", JOB_SETUP)? {
        job.job_type = job_type(v);
    }
    if let Some(v) = opt_enum(p, "units", JOB_SETUP)? {
        job.units = job_units(v);
    }
    if let Some(v) = opt_enum(p, "datum", JOB_SETUP)? {
        job.datum = datum(v);
    }
    if let Some(v) = opt_enum(p, "z_zero", JOB_SETUP)? {
        job.z_zero = z_zero(v);
    }
    if let Some(v) = opt_enum(p, "flip", JOB_SETUP)? {
        job.flip = flip(v);
    }
    if let Some(v) = opt_enum(p, "resolution", JOB_SETUP)? {
        job.resolution = resolution(v);
    }
    if let Some(v) = opt_enum(p, "model_position", JOB_SETUP)? {
        job.model_position = Some(model_position(v));
    }
    // The model's own checks, the way the design's load runs them: a refusal names the value and
    // leaves the design untouched.
    job.check().map_err(|e| bad(JOB_SETUP, e.0))?;
    let material = setup_name(opt_str(p, JOB_NAME_KEY, JOB_SETUP)?, s.doc.routing.as_ref().and_then(|r| r.setup.material_name.clone()));
    let doc = Arc::make_mut(&mut s.doc);
    let setup = &mut doc.routing.get_or_insert_with(RoutingJob::default).setup;
    setup.job = Some(job);
    set_material(setup, material, given(p, JOB_NAME_KEY));
    job_setup_result(s, JOB_SETUP)
}

/// The laser settings a call gives: None when it gives none; `Some(None)` for `null`, the defaults
/// again; else the given ones. Merging happens where the base is known — the design's laser, or the
/// picked machine's.
fn laser_params_given(p: &Value) -> Result<Option<Option<RoutingLaserSetupParams>>> {
    match p.get(MACHINE_LASER_KEY) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => serde_json::from_value::<RoutingLaserSetupParams>(v.clone())
            .map(|params| Some(Some(params)))
            .map_err(|e| bad(MACHINE_SETUP, format!("`laser`: {e}"))),
    }
}

/// The given laser settings over `base`.
fn laser_over(base: &LaserSetup, given: &RoutingLaserSetupParams) -> LaserSetup {
    let mut laser = *base;
    if let Some(v) = given.s_max {
        laser.s_max = v;
    }
    if let Some(v) = given.dynamic_power {
        laser.dynamic_power = v;
    }
    if let Some(v) = given.enable_steppers {
        laser.enable_steppers = v;
    }
    if let Some(v) = given.air_assist_codes {
        laser.air_assist_codes = v;
    }
    if let Some(v) = given.return_home {
        laser.return_home = v;
    }
    laser
}

/// Every setting `reset: "all"` puts back, in the order the reports name them.
const ALL_SETTINGS: &[MachineSetting] = &[
    MachineSetting::SafeZ,
    MachineSetting::PlungeGap,
    MachineSetting::HomeX,
    MachineSetting::HomeY,
    MachineSetting::HomeZ,
    MachineSetting::ReturnHome,
    MachineSetting::Units,
    MachineSetting::ToolChange,
    MachineSetting::SpindleDelayS,
    MachineSetting::SpindleStart,
    MachineSetting::Dialect,
    MachineSetting::ChangeSpot,
    MachineSetting::LaserSMax,
    MachineSetting::LaserDynamicPower,
    MachineSetting::LaserEnableSteppers,
    MachineSetting::LaserAirAssistCodes,
    MachineSetting::LaserReturnHome,
];

/// A setting's name as `reset` takes it and the reports name its overrides.
fn setting_key(setting: MachineSetting) -> &'static str {
    match setting {
        MachineSetting::SafeZ => "safe_z",
        MachineSetting::PlungeGap => "plunge_gap",
        MachineSetting::HomeX => "home_x",
        MachineSetting::HomeY => "home_y",
        MachineSetting::HomeZ => "home_z",
        MachineSetting::ReturnHome => "return_home",
        MachineSetting::Units => "units",
        MachineSetting::ToolChange => "tool_change",
        MachineSetting::SpindleDelayS => "spindle_delay_s",
        MachineSetting::SpindleStart => "spindle_start",
        MachineSetting::Dialect => "dialect",
        MachineSetting::ChangeSpot => "change_spot",
        MachineSetting::LaserSMax => "laser_s_max",
        MachineSetting::LaserDynamicPower => "laser_dynamic_power",
        MachineSetting::LaserEnableSteppers => "laser_enable_steppers",
        MachineSetting::LaserAirAssistCodes => "laser_air_assist_codes",
        MachineSetting::LaserReturnHome => "laser_return_home",
    }
}

/// The job's units as the machine's `Units`: the mapping `Setup::machine_or_default` uses while no
/// CNC Setup is saved, and the value a machine that pins no units takes — the G-code units
/// follow the job's until the machine says otherwise.
fn job_gcode_units(setup: Option<&solidcraft_feature_routing::Setup>) -> Units {
    match setup.and_then(|s| s.job.as_ref()).map(|j| j.units) {
        Some(JobUnits::In) => Units::Inch,
        _ => Units::Mm,
    }
}

/// One setting to the machine's value: the G-code half into `machine`, the laser's into `laser`. A
/// machine that does not pin the units takes the job's (`job_units`): a reset puts them back rather
/// than leave whatever the job holds.
fn copy_setting(machine: &mut MachineSetup, laser: &mut LaserSetup, live: &Machine, setting: MachineSetting, job_units: Units) {
    match setting {
        MachineSetting::SafeZ => machine.safe_z = live.safe_z,
        MachineSetting::PlungeGap => machine.plunge_gap = live.plunge_gap,
        MachineSetting::HomeX => machine.home_x = live.home_x,
        MachineSetting::HomeY => machine.home_y = live.home_y,
        MachineSetting::HomeZ => machine.home_z = live.home_z,
        MachineSetting::ReturnHome => machine.return_home = live.return_home,
        MachineSetting::Units => machine.units = live.units.unwrap_or(job_units),
        MachineSetting::ToolChange => machine.tool_change = live.tool_change,
        MachineSetting::SpindleDelayS => machine.spindle_delay_s = live.spindle_delay_s,
        MachineSetting::SpindleStart => machine.spindle_start = live.spindle_start,
        MachineSetting::Dialect => machine.dialect = live.dialect,
        MachineSetting::ChangeSpot => {
            (machine.change_spot, machine.change_spot_x, machine.change_spot_y) = (live.change_spot, live.change_spot_x, live.change_spot_y);
        }
        MachineSetting::LaserSMax => laser.s_max = live.laser_setup.s_max,
        MachineSetting::LaserDynamicPower => laser.dynamic_power = live.laser_setup.dynamic_power,
        MachineSetting::LaserEnableSteppers => laser.enable_steppers = live.laser_setup.enable_steppers,
        MachineSetting::LaserAirAssistCodes => laser.air_assist_codes = live.laser_setup.air_assist_codes,
        MachineSetting::LaserReturnHome => laser.return_home = live.laser_setup.return_home,
    }
}

/// Whether a setting differs from the machine's value for it — the machine's own where it pins one,
/// and for units, the job's (`job_units`) where the machine pins none: the G-code units follow the
/// job's until the machine says otherwise, so a job whose units have moved since the pick, or that
/// set its own, reads as overriding them. The link's report and `update` both ask this, so `update`
/// keeps every override the report lists — units too; `reset` puts them back.
fn overridden(setting: MachineSetting, machine: &MachineSetup, laser: &LaserSetup, snap: &Machine, job_units: Units) -> bool {
    match setting {
        MachineSetting::SafeZ => machine.safe_z != snap.safe_z,
        MachineSetting::PlungeGap => machine.plunge_gap != snap.plunge_gap,
        MachineSetting::HomeX => machine.home_x != snap.home_x,
        MachineSetting::HomeY => machine.home_y != snap.home_y,
        MachineSetting::HomeZ => machine.home_z != snap.home_z,
        MachineSetting::ReturnHome => machine.return_home != snap.return_home,
        MachineSetting::Units => match snap.units {
            Some(u) => machine.units != u,
            None => machine.units != job_units,
        },
        MachineSetting::ToolChange => machine.tool_change != snap.tool_change,
        MachineSetting::SpindleDelayS => machine.spindle_delay_s != snap.spindle_delay_s,
        MachineSetting::SpindleStart => machine.spindle_start != snap.spindle_start,
        MachineSetting::Dialect => machine.dialect != snap.dialect,
        MachineSetting::ChangeSpot => {
            (machine.change_spot, machine.change_spot_x, machine.change_spot_y) != (snap.change_spot, snap.change_spot_x, snap.change_spot_y)
        }
        MachineSetting::LaserSMax => laser.s_max != snap.laser_setup.s_max,
        MachineSetting::LaserDynamicPower => laser.dynamic_power != snap.laser_setup.dynamic_power,
        MachineSetting::LaserEnableSteppers => laser.enable_steppers != snap.laser_setup.enable_steppers,
        MachineSetting::LaserAirAssistCodes => laser.air_assist_codes != snap.laser_setup.air_assist_codes,
        MachineSetting::LaserReturnHome => laser.return_home != snap.laser_setup.return_home,
    }
}

/// The design's copy of a setting follows the machine's: what `reset` and `update` did to it, so
/// a setting reset or updated stays that way and one left alone still reads as it was picked.
fn patch_snapshot(snap: &mut Machine, live: &Machine, setting: MachineSetting) {
    match setting {
        MachineSetting::SafeZ => snap.safe_z = live.safe_z,
        MachineSetting::PlungeGap => snap.plunge_gap = live.plunge_gap,
        MachineSetting::HomeX => snap.home_x = live.home_x,
        MachineSetting::HomeY => snap.home_y = live.home_y,
        MachineSetting::HomeZ => snap.home_z = live.home_z,
        MachineSetting::ReturnHome => snap.return_home = live.return_home,
        MachineSetting::Units => snap.units = live.units,
        MachineSetting::ToolChange => snap.tool_change = live.tool_change,
        MachineSetting::SpindleDelayS => snap.spindle_delay_s = live.spindle_delay_s,
        MachineSetting::SpindleStart => snap.spindle_start = live.spindle_start,
        MachineSetting::Dialect => snap.dialect = live.dialect,
        MachineSetting::ChangeSpot => {
            (snap.change_spot, snap.change_spot_x, snap.change_spot_y) = (live.change_spot, live.change_spot_x, live.change_spot_y)
        }
        MachineSetting::LaserSMax => snap.laser_setup.s_max = live.laser_setup.s_max,
        MachineSetting::LaserDynamicPower => snap.laser_setup.dynamic_power = live.laser_setup.dynamic_power,
        MachineSetting::LaserEnableSteppers => snap.laser_setup.enable_steppers = live.laser_setup.enable_steppers,
        MachineSetting::LaserAirAssistCodes => snap.laser_setup.air_assist_codes = live.laser_setup.air_assist_codes,
        MachineSetting::LaserReturnHome => snap.laser_setup.return_home = live.laser_setup.return_home,
    }
}

/// The design's copy of its machine, and the machine in the list now: the copy by its id, or — for
/// a design from before the pick — the list's machine by its name, in any case.
fn linked_pair(setup: &solidcraft_feature_routing::Setup, db: Option<&Machines>) -> Option<(Machine, Option<Machine>)> {
    if let Some(entry) = &setup.machine_entry {
        let live = db.and_then(|db| db.machines.iter().find(|m| m.id == entry.id)).cloned();
        return Some((entry.clone(), live));
    }
    let live = db?.find(setup.machine_name.as_deref()?).cloned()?;
    Some((live.clone(), Some(live)))
}

/// The job's machine against the user's list, for the reports: `None` when the job has no machine
/// name at all. A name the list doesn't have reads as a machine the list doesn't have — kept as it
/// is, never renamed or dropped.
fn machine_link_state(setup: &solidcraft_feature_routing::Setup, db: Option<&Machines>) -> Option<MachineLinkState> {
    let name = setup.machine_name.clone()?;
    let linked = linked_pair(setup, db);
    let in_list = linked.as_ref().is_some_and(|(_, live)| live.is_some());
    // A machine that pins no units takes the job's: the G-code units follow the job's until the
    // machine says otherwise.
    let job_units = job_gcode_units(Some(setup));
    // Changed means the machine's settings are not the settings the job copied: the machine's
    // current value against the design's copy, setting by setting. A machine's notes or name are
    // not settings the job holds, so an edit to them alone does not read as changed — and
    // `update` can put every setting back, which a whole-entry comparison never could.
    let changed = match &linked {
        Some((snap, Some(live))) => {
            let mut machine = live.machine_setup();
            // Both sides of the units comparison take the job's where the machine pins none, so a
            // machine that follows the job's units never reads as changed by them.
            machine.units = live.units.unwrap_or(job_units);
            let laser = live.laser_setup;
            // The drill head and the rotary axis are the machine's alone, no settings of the job's: an
            // `update` takes them.
            live.drill_bank != snap.drill_bank
                || live.rotary != snap.rotary
                || ALL_SETTINGS.iter().any(|s| overridden(*s, &machine, &laser, snap, job_units))
        }
        _ => false,
    };
    // The overrides are the job's settings against its copy of the machine — the pick, or the
    // machine the name links to — so a machine edited later still shows what the job set itself.
    // For units the machine's value is the job's, so a job whose units have moved since the pick
    // reads as overriding them, until `reset` or `update` puts the job's units back.
    let overrides = match &linked {
        Some((snap, _)) => {
            let machine = setup.machine_or_default();
            let laser = setup.laser_or_default();
            ALL_SETTINGS.iter().copied().filter(|s| overridden(*s, &machine, &laser, snap, job_units)).map(setting_key).map(str::to_string).collect()
        }
        None => Vec::new(),
    };
    let id = linked.map(|(snap, _)| snap.id.clone());
    Some(MachineLinkState { name, id, in_list, changed, overrides })
}

fn run_machine_setup(s: &mut Session, p: &Value) -> Result<Value> {
    // SolidCraft's own library, read the way `routing.machine.list` reads it: a plugin's or an
    // agent's file scope must not tell these reports the user's list is empty.
    match machines::folder() {
        Some(dir) => store::app_files(&dir, MACHINE_SETUP, || machine_setup_in(s, p, Some(dir.as_path()))),
        None => machine_setup_in(s, p, None),
    }
}

/// `routing.machine_setup`, with the machine library read from `dir`: `None` where the system has
/// no per-user data folder — reads and plain writes still work, and a `machine` pick, `reset` or
/// `update` is refused for want of the library.
pub fn machine_setup_in(s: &mut Session, p: &Value, dir: Option<&Path>) -> Result<Value> {
    machine_setup_at(s, p, dir, libraries::folder().as_deref())
}

/// `routing.machine_setup` with the machine library read from `dir` and the tool library folder
/// `tools`: the engine tests' seam for a pick that opens its machine's tool database.
pub fn machine_setup_at(s: &mut Session, p: &Value, dir: Option<&Path>, tools: Option<&Path>) -> Result<Value> {
    reject_unknown_fields(p, MACHINE_SETUP)?;
    let pick = opt_str(p, "machine", MACHINE_SETUP)?;
    let name_given = opt_str(p, MACHINE_NAME_KEY, MACHINE_SETUP)?;
    let reset = opt_enum(p, "reset", MACHINE_SETUP)?;
    let update = opt_bool(p, "update", MACHINE_SETUP)?;
    let laser_given = laser_params_given(p)?;
    if !fields_given(p, MACHINE_SETUP, &[]) && laser_given.is_none() {
        return machine_setup_result(s, MACHINE_SETUP, dir);
    }
    // The library, read whole when the call picks, resets or updates — a pick from a library that
    // can't be read would copy a machine that isn't there. A plain write reads it only to report
    // the job's machine and to pin a link by name, and one that can't be read leaves both undone. A
    // call that names no machine on a design that has none never reads it at all (the engine tests
    // run on designs with no machine, and they must never touch the user's folder).
    let strict = pick.is_some() || reset.is_some() || update == Some(true);
    let held = s.doc.routing.as_ref().map(|r| &r.setup);
    let reads = strict || name_given.as_deref().is_some_and(|n| !n.trim().is_empty()) || held.is_some_and(|setup| setup.machine_name.is_some());
    let db = if reads {
        match dir {
            Some(d) => match machines::read(d, MACHINE_SETUP) {
                Ok(db) => Some(db),
                Err(e) if strict => return Err(e),
                Err(_) => None,
            },
            None if strict => return Err(bad(MACHINE_SETUP, "this system has no per-user data folder to keep machines in")),
            None => None,
        }
    } else {
        None
    };
    // The machine the call picks, by its name or id in any case.
    let picked: Option<Machine> = match pick.as_deref() {
        Some(k) => Some(
            db.as_ref()
                .and_then(|db| db.find(k))
                .cloned()
                .ok_or_else(|| bad(MACHINE_SETUP, format!("your machines have no `{}`: pick one `routing.machine.list` shows", k.trim())))?,
        ),
        None => None,
    };
    // A pick and a different name don't go together: the job's settings and its copy belong to the
    // machine picked, and the name is what its cutting data and tool numbers are looked up by. A
    // name that is the machine picked — its name or id in any case — is the pick's own.
    if let (Some(m), Some(name)) = (&picked, name_given.as_deref())
        && name.trim().is_empty()
    {
        return Err(bad(
            MACHINE_SETUP,
            format!(
                "a pick can't clear `machine_name`: picking {} sets it to the machine's name — leave `machine_name` out, or clear it on its own",
                m.name
            ),
        ));
    }
    if let (Some(m), Some(name)) = (&picked, name_given.as_deref())
        && !db.as_ref().is_some_and(|db| db.find(name).is_some_and(|found| found.id == m.id))
    {
        return Err(bad(
            MACHINE_SETUP,
            format!(
                "a pick with a different `machine_name` is refused: `{}` is not the machine picked, `{}`; the job's cutting data and tool numbers are looked up by the machine's name — give the machine's own name or id in any case, or set a different name on its own",
                name.trim(),
                m.name
            ),
        ));
    }
    // A machine that pins no units takes the job's units.
    let job_units = job_gcode_units(held);
    let linked = held.and_then(|setup| linked_pair(setup, db.as_ref()));
    // The machine `reset` and `update` work through: the pick when the call gives one, else the
    // machine the design links to. Both need a machine in the list — a job off one keeps its
    // settings and is told so.
    let target = if reset.is_some() || update == Some(true) {
        Some(
            picked
                .clone()
                .or_else(|| linked.as_ref().and_then(|(_, live)| live.clone()))
                .ok_or_else(|| match held.filter(|setup| setup.machine_entry.is_some()).and_then(|setup| setup.machine_name.clone()) {
                    Some(name) => bad(
                        MACHINE_SETUP,
                        format!(
                            "the machine `{name}` is no longer in your list: the job keeps its settings; pick a machine with `machine` to reset or update to"
                        ),
                    ),
                    None => bad(MACHINE_SETUP, "`reset` and `update` need the job on a machine in your list: pick one with `machine`"),
                })?,
        )
    } else {
        picked.clone()
    };
    // The CNC Setup and the laser settings the call writes, and the design's copy of the
    // machine: the pick's copy first, then `reset` and `update`, then the fields given — which
    // override the copied ones. Nothing is ever written back to the machine.
    let current = s.doc.routing.as_ref().map(|r| r.setup.machine_or_default()).unwrap_or_default();
    let mut machine = current;
    let mut laser = match (&picked, held) {
        (Some(m), _) => m.laser_setup,
        (None, Some(setup)) => setup.laser.unwrap_or_default(),
        (None, None) => LaserSetup::default(),
    };
    let mut entry = held.and_then(|setup| setup.machine_entry.clone());
    if let Some(m) = &picked {
        // Picking copies every setting the machine holds. The job's own rows stay the job's — the
        // model's position and gap are not the machine's to set — and a machine
        // that pins no units takes the job's, not whatever a saved setup froze.
        machine = m.machine_setup();
        machine.model_position = current.model_position;
        machine.model_gap = current.model_gap;
        machine.units = m.units.unwrap_or(job_units);
        laser = m.laser_setup;
        entry = Some(m.clone());
    }
    let laser_start = laser;
    // `reset`: the settings named back to the machine's values, and the design's copy follows for
    // those settings — a setting reset stays reset, and a machine that changed elsewhere still
    // reads changed.
    if let (Some(reset), Some(live)) = (reset.as_ref(), target.as_ref()) {
        let mut snap = entry.clone().unwrap_or_else(|| live.clone());
        let settings: Vec<MachineSetting> = match reset {
            MachineReset::All => ALL_SETTINGS.to_vec(),
            MachineReset::Settings(v) => v.clone(),
        };
        for setting in settings {
            copy_setting(&mut machine, &mut laser, live, setting, job_units);
            patch_snapshot(&mut snap, live, setting);
        }
        entry = Some(snap);
    }
    // `update`: the machine's current values for the settings the job does not override; the
    // overrides stay. The overrides are the ones the link reports: G-code units that differ from
    // the job's, on a machine that pins none, are one of them and stay; `reset` puts them back. The
    // design's copy becomes the machine as it is now, whole, so the machine no longer reads as
    // changed, and an override is still one against the machine's new value.
    if update == Some(true)
        && let (Some(live), Some(snap)) = (target.as_ref(), entry.as_ref())
    {
        for setting in ALL_SETTINGS {
            if !overridden(*setting, &machine, &laser, snap, job_units) {
                copy_setting(&mut machine, &mut laser, live, *setting, job_units);
            }
        }
        entry = Some(live.clone());
    }
    // The fields given: the last word, over the pick's copy and over `reset` and `update`.
    if fields_given(p, MACHINE_SETUP, &[MACHINE_NAME_KEY, MACHINE_LASER_KEY]) {
        if let Some(v) = opt_num(p, "safe_z", MACHINE_SETUP)? {
            machine.safe_z = v;
        }
        if let Some(v) = opt_num(p, "plunge_gap", MACHINE_SETUP)? {
            machine.plunge_gap = Some(v);
        }
        if let Some(v) = opt_num(p, "model_gap", MACHINE_SETUP)? {
            machine.model_gap = v;
        }
        if let Some(v) = opt_num(p, "home_x", MACHINE_SETUP)? {
            machine.home_x = v;
        }
        if let Some(v) = opt_num(p, "home_y", MACHINE_SETUP)? {
            machine.home_y = v;
        }
        if let Some(v) = opt_num(p, "home_z", MACHINE_SETUP)? {
            machine.home_z = v;
        }
        if let Some(v) = opt_num(p, "spindle_delay_s", MACHINE_SETUP)? {
            machine.spindle_delay_s = v;
        }
        if let Some(v) = opt_bool(p, "return_home", MACHINE_SETUP)? {
            machine.return_home = v;
        }
        if let Some(v) = opt_bool(p, "change_spot", MACHINE_SETUP)? {
            machine.change_spot = v;
        }
        if let Some(v) = opt_num(p, "change_spot_x", MACHINE_SETUP)? {
            machine.change_spot_x = v;
        }
        if let Some(v) = opt_num(p, "change_spot_y", MACHINE_SETUP)? {
            machine.change_spot_y = v;
        }
        if let Some(v) = opt_enum(p, "model_position", MACHINE_SETUP)? {
            machine.model_position = model_position(v);
        }
        if let Some(v) = opt_enum(p, "units", MACHINE_SETUP)? {
            machine.units = gcode_units(v);
        }
        if let Some(v) = opt_enum(p, "tool_change", MACHINE_SETUP)? {
            machine.tool_change = tool_change(v);
        }
        if let Some(v) = opt_enum(p, "spindle_start", MACHINE_SETUP)? {
            machine.spindle_start = Some(spindle_start(v));
        }
        if let Some(v) = opt_enum(p, "dialect", MACHINE_SETUP)? {
            machine.dialect = dialect(v);
        }
        machine.check().map_err(|e| bad(MACHINE_SETUP, e.0))?;
    }
    // The laser settings the call writes: `null` puts back the defaults, saved as none; the given
    // ones go over what the call has built so far; else the design's laser stays as it is unless
    // a pick, a reset or an update moved it.
    let laser_out: Option<Option<LaserSetup>> = match &laser_given {
        Some(None) => Some(None),
        Some(Some(params)) => Some(Some(laser_over(&laser, params))),
        None if picked.is_some() || laser != laser_start => Some(Some(laser)),
        None => None,
    };
    if let Some(Some(l)) = &laser_out {
        l.check().map_err(|e| bad(MACHINE_SETUP, e))?;
    }
    // machine_name: the same rules as the Job Setup's material_name, and the same rule the job's
    // cutting data follows — the name is what each tool's feeds and numbers are looked up by, so it
    // never sits on another machine's settings. A pick sets the machine's own name; a pick with a
    // different name is refused above. A given name that trims to nothing clears it: the name goes,
    // and with it the design's copy of the machine.
    let clearing = name_given.as_deref().is_some_and(|n| n.trim().is_empty());
    // Clearing the name unlinks the design's copy of the machine; the job's settings stay, as its
    // own. So does a new name: the copy belongs to the machine the name replaces — its settings and
    // its cutting data would disagree — so the copy goes and the link follows the name, by the
    // list's machine where it has one. A name that is the copy's own machine — its id, or its name
    // in any case — keeps the copy: a spelling of the machine the job is on.
    let renamed_away = match (name_given.as_deref(), clearing, entry.as_ref()) {
        (Some(name), false, Some(copy)) => {
            let same = db.as_ref().is_some_and(|db| db.find(name).is_some_and(|found| found.id == copy.id)) || copy.is_named(name);
            !same
        }
        _ => false,
    };
    let machine_name = match &name_given {
        Some(_) => setup_name(name_given, held.and_then(|setup| setup.machine_name.clone())),
        None => picked.as_ref().map(|m| m.name.clone()).or_else(|| held.and_then(|setup| setup.machine_name.clone())),
    };
    let mut entry = if clearing || renamed_away { None } else { entry };
    // A write to a design that links by name only pins the link: the copy is the machine as it is
    // now, by its id from here on.
    if entry.is_none()
        && let Some(name) = machine_name.as_deref()
    {
        entry = db.as_ref().and_then(|db| db.find(name)).cloned();
    }
    // The machine's default tool database: a pick gives the job the library its machine points at,
    // unless the design already chose one, which it keeps. Read before the write, so a library the
    // folder lacks refuses the pick and changes nothing.
    let tool_library = match (&picked, held.and_then(|setup| setup.library.as_ref())) {
        (Some(m), None) => match (m.library.as_deref(), tools) {
            (Some(name), Some(folder)) => Some(libraries::for_machine(s, &m.name, (m.library_id.as_deref(), name), folder, MACHINE_SETUP)?),
            (Some(_), None) => return Err(bad(MACHINE_SETUP, "this system has no tool library folder for the machine's tool library")),
            (None, _) => None,
        },
        _ => None,
    };
    // A call that gives no CNC Setup field writes the name and the laser alone and leaves
    // `setup.machine` as it is, `None` included — the same rule as the Job Setup's — and a call
    // that changes nothing opens no section.
    if fields_given(p, MACHINE_SETUP, &[MACHINE_NAME_KEY, MACHINE_LASER_KEY])
        || machine_name.is_some()
        || laser_given.is_some_and(|l| l.is_some())
        || s.doc.routing.is_some()
    {
        let doc = Arc::make_mut(&mut s.doc);
        let job = doc.routing.get_or_insert_with(RoutingJob::default);
        if let Some((library, library_id, tools)) = tool_library {
            job.tools.tools = tools;
            job.tools.library = Some(library.clone());
            job.setup.library = Some(library);
            job.setup.library_id = library_id;
        }
        let setup = &mut job.setup;
        if fields_given(p, MACHINE_SETUP, &[MACHINE_NAME_KEY, MACHINE_LASER_KEY]) {
            setup.machine = Some(machine);
        }
        setup.machine_name = machine_name;
        setup.machine_entry = entry;
        if let Some(laser) = laser_out {
            setup.laser = laser;
        }
    }
    machine_setup_result(s, MACHINE_SETUP, dir)
}

fn run_list(s: &mut Session, p: &Value) -> Result<Value> {
    // SolidCraft's own library, read the way `routing.machine.list` reads it: a plugin's or an
    // agent's file scope must not tell this report the user's list is empty.
    match machines::folder() {
        Some(dir) => store::app_files(&dir, LIST, || list_in(s, p, Some(dir.as_path()))),
        None => list_in(s, p, None),
    }
}

/// `routing.list` with the machine library read from `dir` instead of the app's own folder — the
/// engine tests' seam, as [`machine_setup_in`]. The call takes no parameters and refuses none, so
/// `p` goes unread.
pub fn list_in(s: &mut Session, _p: &Value, dir: Option<&Path>) -> Result<Value> {
    let Some(routing) = s.doc.routing.as_ref() else {
        return value_of(
            &ListResult {
                toolpaths: Vec::new(),
                merges: Vec::new(),
                tools: Vec::new(),
                library: None,
                material_name: None,
                material: None,
                machine_name: None,
                machine_link: None,
                machine: None,
            },
            LIST,
        );
    };
    let model = s.model.state();
    let placed = shown_setup(&model, &s.doc.canvases, &routing.setup, &routing.job, &s.hidden_body_names());
    let mut toolpaths = Vec::with_capacity(routing.job.toolpaths.len());
    for tp in &routing.job.toolpaths {
        // The state: the design's sources and setups as they are now, against the fingerprint the
        // toolpath was last computed from.
        let (state, why) = match toolpath_state(&s.doc, &model, &placed, tp) {
            ToolpathState::UpToDate => (RoutingToolpathState::UpToDate, None),
            ToolpathState::Stale => (RoutingToolpathState::Stale, None),
            ToolpathState::NeverComputed => (RoutingToolpathState::NeverComputed, None),
            ToolpathState::NeedsAttention(w) => (RoutingToolpathState::NeedsAttention, Some(w)),
        };
        let (cutting_data, cutting_note) = toolpaths::cutting_of(routing, tp);
        toolpaths.push(ToolpathEntry {
            cutting_data,
            cutting_note,
            tool_changed: routing.tools.changed_tool(tp, &routing.setup),
            id: tp.id.0,
            name: tp.name.clone(),
            kind: serde_json::to_value(&tp.kind)
                .map_err(|e| EngineError::Internal(LIST.to_string(), format!("the toolpath's kind could not be serialized: {e}")))?,
            sources: tp.sources.len(),
            state,
            why,
            enabled: tp.enabled,
            material_side: if tp.side == solidcraft_feature_routing::setup::Side::Two { 2 } else { 1 },
            copies: toolpaths::copies_of(tp),
        });
    }
    let setup = &routing.setup;
    // The job's machine against the user's list, read for the report only — and only when the job
    // has a machine to report: without a name the link is null, and a design that never picked a
    // machine never reads the library. A library that can't be read leaves the link saying the list
    // has none.
    let db = if setup.machine_name.is_some() { dir.and_then(|d| machines::read(d, LIST).ok()) } else { None };
    value_of(
        &ListResult {
            toolpaths,
            merges: routing.job.merges.iter().map(|m| manage::merge_entry(&routing.job, m)).collect(),
            tools: tools::tool_states(s),
            library: routing.tools.library.clone(),
            material_name: setup.material_name.clone(),
            material: setup.material.as_ref().map(|m| materials::state(&m.material)),
            machine_name: setup.machine_name.clone(),
            machine_link: machine_link_state(setup, db.as_ref()),
            machine: setup.machine_entry.as_ref().map(machines::state),
        },
        LIST,
    )
}

/// The Job Setup with the material's box: the part's when no size is set.
fn placed_job(s: &Session) -> Option<JobSetup> {
    let routing = s.doc.routing.as_ref()?;
    shown_setup(&s.model.state(), &s.doc.canvases, &routing.setup, &routing.job, &s.hidden_body_names()).job
}

/// The Job Setup as the design holds it, or nulls when it has none yet.
fn job_setup_result(s: &Session, cmd: &str) -> Result<Value> {
    let setup = s.doc.routing.as_ref().map(|r| &r.setup);
    value_of(
        &JobSetupResult {
            job: placed_job(s).as_ref().map(job_setup_state),
            material_name: setup.and_then(|s| s.material_name.clone()),
            material: setup.and_then(|s| s.material.as_ref()).map(|m| materials::state(&m.material)),
        },
        cmd,
    )
}

/// The CNC Setup as the design holds it, or nulls when it has none yet, and the job's machine
/// against the user's list. The library is read for the report only: one that can't be read leaves
/// the link saying the list has none.
fn machine_setup_result(s: &Session, cmd: &str, dir: Option<&Path>) -> Result<Value> {
    let setup = s.doc.routing.as_ref().map(|r| &r.setup);
    // The library is read for the link only, and only when the design has a machine to link:
    // without a name the link is null, and a design that never picked a machine never reads the
    // user's folder (the engine tests run on designs with no machine).
    let db = if setup.is_some_and(|s| s.machine_name.is_some()) { dir.and_then(|d| machines::read(d, cmd).ok()) } else { None };
    value_of(
        &MachineSetupResult {
            machine: setup.and_then(|s| s.machine.as_ref()).map(machine_setup_state),
            machine_name: setup.and_then(|s| s.machine_name.clone()),
            machine_link: setup.and_then(|s| machine_link_state(s, db.as_ref())),
            laser: setup.and_then(|s| s.laser.as_ref()).map(|l| RoutingLaserSetupState {
                s_max: l.s_max,
                dynamic_power: l.dynamic_power,
                enable_steppers: l.enable_steppers,
                air_assist_codes: l.air_assist_codes,
                return_home: l.return_home,
            }),
        },
        cmd,
    )
}

fn value_of<T: Serialize>(v: &T, cmd: &str) -> Result<Value> {
    serde_json::to_value(v).map_err(|e| EngineError::Internal(cmd.to_string(), format!("the result could not be serialized: {e}")))
}

fn job_setup_state(job: &JobSetup) -> JobSetupState {
    JobSetupState {
        job_type: job_type_out(job.job_type),
        units: job_units_out(job.units),
        width: job.width,
        height: job.height,
        thickness: job.thickness,
        x: job.x,
        y: job.y,
        fit_to_part: job.fitted(),
        datum: datum_out(job.datum),
        use_offset: job.use_offset,
        offset_x: job.offset_x,
        offset_y: job.offset_y,
        z_zero: z_zero_out(job.z_zero),
        zero_same_side: job.zero_same_side,
        flip: flip_out(job.flip),
        resolution: resolution_out(job.resolution),
        model_position: job.model_position.map(model_position_out),
        model_gap: job.model_gap,
    }
}

fn machine_setup_state(machine: &MachineSetup) -> MachineSetupState {
    MachineSetupState {
        safe_z: machine.safe_z,
        plunge_gap: machine.plunge_gap,
        model_position: model_position_out(machine.model_position),
        model_gap: machine.model_gap,
        home_x: machine.home_x,
        home_y: machine.home_y,
        home_z: machine.home_z,
        return_home: machine.return_home,
        units: gcode_units_out(machine.units),
        tool_change: tool_change_out(machine.tool_change),
        spindle_delay_s: machine.spindle_delay_s,
        spindle_start: machine.spindle_start.map(spindle_start_out),
        dialect: dialect_out(machine.dialect),
        change_spot: machine.change_spot,
        change_spot_x: machine.change_spot_x,
        change_spot_y: machine.change_spot_y,
    }
}

/// The contract's enums and the model's carry the same variants, in the same `snake_case` spellings;
/// each pair of conversions is one list, so a variant added on one side fails to compile until the
/// other carries it too.
macro_rules! enum_pair {
    ($in:ident, $out:ident, $contract:ty, $model:ty { $($v:ident),+ $(,)? }) => {
        fn $in(v: $contract) -> $model {
            match v {
                $(<$contract>::$v => <$model>::$v),+
            }
        }
        fn $out(v: $model) -> $contract {
            match v {
                $(<$model>::$v => <$contract>::$v),+
            }
        }
    };
}

enum_pair!(job_type, job_type_out, RoutingJobType, JobType { SingleSided, DoubleSided });
enum_pair!(job_units, job_units_out, RoutingJobUnits, JobUnits { Mm, In });
enum_pair!(datum, datum_out, RoutingDatum, Datum { LowerLeft, LowerRight, UpperLeft, UpperRight, Center });
enum_pair!(z_zero, z_zero_out, RoutingZZero, ZZero { Surface, Bed });
enum_pair!(flip, flip_out, RoutingFlip, Flip { EndOverEnd, SideOverSide });
enum_pair!(resolution, resolution_out, RoutingResolution, Resolution { Standard, High, VeryHigh });
enum_pair!(model_position, model_position_out, RoutingModelPosition, ModelPosition { GapAbove, GapBelow });
enum_pair!(gcode_units, gcode_units_out, RoutingGcodeUnits, Units { Mm, Inch });
enum_pair!(tool_change, tool_change_out, RoutingToolChange, ToolChange { Pause, M6 });
enum_pair!(spindle_start, spindle_start_out, RoutingSpindleStart, SpindleStart { Pause, Wait, None });
enum_pair!(head_direction, head_direction_out, RoutingHeadDirection, HeadDirection { XPlus, XMinus, YPlus, YMinus });
enum_pair!(rotary_word, rotary_word_out, RoutingRotaryWord, RotaryWord { A, B });
enum_pair!(
    tool_kind,
    tool_kind_out,
    RoutingToolKind,
    ToolKind { EndMill, BallNose, BullNose, TaperedBallNose, VBit, Drill, ThreadMill, Laser, Keyhole, DragKnife }
);
enum_pair!(dialect, dialect_out, RoutingDialect, Dialect { Grbl, Mach, Masso, LinuxCnc, Marlin });
