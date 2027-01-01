//! Turning a toolpath's kind into cuttable geometry: the kind's parameters become a solidcore spec
//! and the resolved geometry goes in, and what comes out is the writer's [`Op`]s — the same ops the
//! G-code writer reads, so a toolpath computed here exports without another conversion. The
//! geometry maths stays in solidcore (the layer rule); this crate keeps the choices: which spec
//! each kind's parameters build, which tool quantity the maths reads, and what an operation is
//! named.

use cad_values::{Vec2, Vec3};
use solidcore_toolpath::{
    BallChamferSpec, Bounds, ChamferSpec, Clearing, DragKnifeSpec, DrillSpec, EngraveSpec, FluteSpec, Hatch, InlaySpec, KeyholeSpec, LaserSpec,
    LeadSpec, LineAt, Pass, Passes, Path, PocketSpec, PrismSpec, ProfileSpec, Region, SketchSpec, StraightInlaySpec, TextureSpec, ThreadSpec,
    ToolSpec, Toolpath, VBitSpec, VCarveResult, VCarveSpec, ball_chamfer, chamfer, chamfer_depth, depths_of, drag_knife, drill, drill_bank, flute,
    inlay, inlay_plug_shift, inlay_sheet_gap, keyhole, laser_profile, layer_step, order_circles, order_paths, order_regions, outline_of,
    pocket_after, pocket_tools, prism, profile_lines, quick_engrave, ramp_loop, rounding, sketch_carve, straight_inlay, texture, thread_mill,
    vcarve_regions,
};

use solidcore_toolpath::{
    Cutter, CutterShape, FinishSpec, Gray, GridSpec, Heightmap, ImageError, ImagePlace as SpecPlace, ImageRelief as SpecRelief, LaserPictureSpec,
    LineDir as SpecLineDir, PhotoSpec, RasterDir as SpecRasterDir, ReliefOpError, ReliefSource as SpecSource, RoughSpec, Shading, TurnOver,
    finishing_tools_until, laser_picture, photo_vcarve, roughing_until,
};
use solidcore_toolpath::{MouldingSpec, Rail, moulding_finish, moulding_map, signed_area};

use crate::image::{ImagePlace, ImageRelief, LineDir, PhotoParams};
use crate::job::InlayPart;
use crate::laser::{LaserFill, LaserParams, PassOrder};
use crate::moulding::{MouldingParams, MouldingSide};
use crate::ops::{
    After, ChamferLine, ChamferParams, ChamferSize, CutOrder, Direction, DragKnifeParams, DrillParams, EdgePass, EngraveParams, Fill, FluteParams,
    FluteRamp, InlayParams, KeyholeParams, Lead, OpenSide, PocketParams, PocketStyle, PrismParams, ProfileParams, RampStyle, Side, SketchHatch,
    SketchParams, StartAt, StraightInlayParams, TabShape, TextureParams, ThreadParams, VCarveParams,
};
use crate::relief::{Boundary, DepthOrder, FinishParams, FinishPattern, RasterDir, ReliefSource, RoughParams, RoughPattern};
use crate::setup::Setup;
use crate::source::CurvePoint;
use crate::tool::ToolKind;
use crate::{JobSetup, Kind, Op, RoutingError, Tool, err};
use crate::{LaserPictureParams, PictureShading};

/// What a toolpath cuts, resolved from its [`SourceRef`]s by the caller: the kind says which
/// geometry it reads, and the caller resolves its sources to that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Geometry<'a> {
    /// Closed regions in the sketch plane: what a pocket, chamfer or prism cuts.
    Regions(&'a [Region]),
    /// What a profile or a V-carve cuts, and the places picked on it: where the toolpath keeps
    /// one, where it is now, or `None` when the curve it is on is gone.
    Outlines {
        /// The closed shapes.
        regions: &'a [Region],
        /// The open lines.
        lines: &'a [Vec<Vec2>],
        /// Where the cuts start.
        starts: &'a [Option<Vec2>],
        /// Where tabs stand.
        tabs: &'a [Option<Vec2>],
    },
    /// Circles as (centre, radius): what drilling and thread milling cut.
    Circles(&'a [(Vec2, f64)]),
    /// Closed regions and the job's material, its lower-left and upper-right corners (`None`: the
    /// material has no size of its own, it fits the part): what an inlay cuts, its plug's
    /// background run out to the material's edges when asked.
    OnSheet {
        /// The closed shapes.
        regions: &'a [Region],
        /// The material's rectangle.
        sheet: Option<(Vec2, Vec2)>,
    },
    /// The job's material itself (`None`: no Job Setup), which nothing is picked for.
    Blank(Option<&'a JobSetup>),
    /// Chained sketch lines, and the closed regions among them: fluting follows the open lines,
    /// quick engrave follows every line and fills the regions when asked.
    Lines {
        /// The sketch's curves chained end to end.
        paths: &'a [Path],
        /// The closed regions the same curves bound.
        regions: &'a [Region],
    },
    /// A body's top surface, sampled where [`model_grid`] says: what the 3D kinds cut.
    Model(&'a ModelSamples),
    /// A canvas's picture in gray, as the canvas shows it: what an image relief and Photo
    /// V-carve cut. The setup's Job Setup sets the relief's sampling, as it does a body's.
    Image {
        gray: &'a Gray,
        setup: &'a Setup,
        /// The shapes the boundary follows, when it follows any.
        shape: &'a [Region],
        /// The drawn line Photo V-carve's grooves follow, when they follow one.
        guide: &'a [Vec2],
    },
    /// A moulding's rails and its section: the closed shapes and open lines it runs along, and the
    /// section's points as drawn in its own sketch.
    Moulding {
        /// The closed rails.
        regions: &'a [Region],
        /// The open rails.
        lines: &'a [Vec<Vec2>],
        /// The section, x away from the rail and y up.
        section: &'a [Vec2],
    },
}

/// A profile's or a V-carve's geometry, as [`Geometry::Outlines`] gives it.
#[derive(Clone, Copy)]
struct Outlines<'a> {
    regions: &'a [Region],
    lines: &'a [Vec<Vec2>],
    starts: &'a [Option<Vec2>],
    tabs: &'a [Option<Vec2>],
}

/// A body's top surface as the caller read it on the grid [`model_grid`] gave, and the setup
/// that places it in the material. The caller samples (it has the kernel); this crate turns the
/// samples into the height map the 3D operations cut.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelSamples {
    /// The grid the samples were read on.
    pub grid: GridSpec,
    /// The body's box, model coordinates: its lowest corner.
    pub min: [f64; 3],
    /// Its highest corner.
    pub max: [f64; 3],
    /// The body's highest point straight above each grid point (model Z), row-major from the
    /// bottom row; `None` where the body is not there.
    pub samples: Vec<Option<f64>>,
    /// The job's setups: the model's position and gap in the material.
    pub setup: Setup,
    /// The shapes the boundary follows, when it follows any.
    pub shape: Vec<Region>,
}

/// What each kind reads, for the caller to resolve its sources to ([`Kind`]'s geometry).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    /// Closed regions.
    Regions,
    /// Closed regions, open lines (a profile) and the places picked on them
    /// ([`Geometry::Outlines`]).
    Outlines,
    /// Circles.
    Circles,
    /// Chained lines and the regions they bound.
    Lines,
    /// A body's top surface ([`ModelSamples`]).
    Model,
    /// A canvas's picture ([`Geometry::Image`]).
    Image,
    /// Nothing picked: the job's material ([`Geometry::Blank`]).
    Blank,
    /// The rails, closed and open, and the section drawn in another sketch
    /// ([`Geometry::Moulding`]).
    Moulding,
}

/// The geometry a kind cuts.
pub fn needs(kind: &Kind) -> Needs {
    match kind {
        Kind::Profile(_) | Kind::Vcarve { .. } => Needs::Outlines,
        Kind::Pocket(_) | Kind::Chamfer(_) | Kind::Prism(_) | Kind::Inlay { .. } | Kind::StraightInlay { .. } | Kind::LaserProfile(_) => {
            Needs::Regions
        }
        Kind::Drill(_) | Kind::DrillBank(_) | Kind::ThreadMill(_) | Kind::KeyholeSlot(_) => Needs::Circles,
        Kind::Texture(_) => Needs::Regions,
        Kind::Moulding(_) => Needs::Moulding,
        Kind::QuickEngrave(_) | Kind::Fluting(_) | Kind::DragKnife(_) | Kind::SketchCarve(_) => Needs::Lines,
        Kind::Rounding(_) => Needs::Blank,
        // A 3D toolpath made from an image reads the image, not a body.
        Kind::Roughing3d(RoughParams { image: None, .. }) | Kind::Finishing3d(FinishParams { image: None, .. }) => Needs::Model,
        Kind::Roughing3d(_) | Kind::Finishing3d(_) | Kind::PhotoVcarve(_) | Kind::LaserPicture(_) => Needs::Image,
    }
}

impl Geometry<'_> {
    fn image(&self, what: &str) -> Result<(&Gray, &Setup, &[Region]), RoutingError> {
        match self {
            Geometry::Image { gray, setup, shape, .. } => Ok((gray, setup, shape)),
            _ => err(format!("{what} cuts a canvas's picture")),
        }
    }
    fn model(&self, what: &str) -> Result<&ModelSamples, RoutingError> {
        match self {
            Geometry::Model(m) => Ok(m),
            _ => err(format!("{what} cuts a body")),
        }
    }
    fn regions(&self, what: &str) -> Result<&[Region], RoutingError> {
        match self {
            Geometry::Regions(r) => Ok(r),
            Geometry::Outlines { regions, .. } | Geometry::OnSheet { regions, .. } => Ok(regions),
            _ => err(format!("{what} cuts closed sketch profiles")),
        }
    }
    fn outlines(&self, what: &str) -> Result<Outlines<'_>, RoutingError> {
        match *self {
            Geometry::Outlines { regions, lines, starts, tabs } => Ok(Outlines { regions, lines, starts, tabs }),
            _ => Ok(Outlines { regions: self.regions(what)?, lines: &[], starts: &[], tabs: &[] }),
        }
    }
    fn circles(&self, what: &str) -> Result<&[(Vec2, f64)], RoutingError> {
        match self {
            Geometry::Circles(c) => Ok(c),
            _ => err(format!("{what} cuts sketch circles")),
        }
    }
    fn lines(&self, what: &str) -> Result<(&[Path], &[Region]), RoutingError> {
        match self {
            Geometry::Lines { paths, regions } => Ok((paths, regions)),
            _ => err(format!("{what} follows sketch lines")),
        }
    }
}

/// The most passes one cut may ask for: `pass_depths` splits the depth by the tool's pass depth
/// without limit, and `paths` computes and serialises the whole result in one synchronous call, so
/// a tiny pass depth (a typo, a radians angle, a unit slip) is an out-of-memory away.
const MAX_PASSES: usize = 1_000;
/// The ramp angle: 0 plunges, a ramp runs in this band, and anything else is refused — outside it
/// a ramp is a mistake that cuts something other than asked, and a shallower angle only adds
/// length (the ramp runs `depth / tan(angle)` mm round the ring, lap after lap).
const MIN_RAMP_ANGLE_DEG: f64 = 0.5;
const MAX_RAMP_ANGLE_DEG: f64 = 90.0;
/// An allowance no larger in size than something physical: the ring's length grows with it, and
/// the spec checks bound only what the maths needs.
const MAX_ALLOWANCE_MM: f64 = 1_000.0;
/// The deepest a cut may start below the top, and the longest lead, overcut, ramp distance or
/// boundary offset, mm: past it the number is a mistake, and the work grows with it.
const MAX_DISTANCE_MM: f64 = 10_000.0;
/// The most tools one toolpath may run after its first.
pub const MAX_MORE_TOOLS: usize = 8;
/// The finest flattening and sampling step a kind may ask for, mm. A step is how finely curves are
/// followed: fluting samples each line at it, and the offsets flatten their arcs at it, so the work
/// grows as one over the step.
const MIN_STEP_MM: f64 = 0.01;
/// The most helical turns one thread may ask for: its length over the pitch, times the radial
/// passes (each turn is a few dozen moves round each circle).
const MAX_THREAD_TURNS: usize = 2_000;
/// The narrowest spacing an engraving's fill may ask for, mm: the fill's rows (or loops) are its
/// fill step-over times the cut's width apart, and their count grows as one over it.
const MIN_FILL_SPACING_MM: f64 = 0.01;
/// A diamond drag's pressure, mm below the top: a spring's pre-load, not a depth of cut.
const MIN_DRAG_PRESSURE_MM: f64 = 0.05;
const MAX_DRAG_PRESSURE_MM: f64 = 5.0;
/// The most moves one toolpath may compute in all. The input bounds keep every parameter finite,
/// but the work is the region's size over the tool's diameter times the pass count: a tiny diameter
/// multiplies a pocket's rings without end (a Ø 0.01 tool over 100 passes computed 3.7 million
/// moves — minutes of work and gigabytes of memory — before the result was refused). Every depth
/// pass of a profile or a pocket cuts the same XY paths, so one pass answers for the whole: its
/// move count times the pass count is what the cut asks for, and past this bound it is refused
/// before the rest is computed ([`within_budget`]). The count is an estimate — tabs, ramps and the
/// links between depth passes move a few moves either way — so `paths` keeps its report cap, the
/// same number, as the last line of defence.
pub const MAX_MOVES: usize = 250_000;

/// The count `pass_depths` makes: the depth over the tool's pass depth, at least one — the same
/// formula the maths splits the depth by, so the bounds and the budget count the same passes.
fn pass_count(depth: f64, pass_depth: f64) -> usize {
    (depth / pass_depth - 1e-9).ceil().max(1.0) as usize
}

/// The bounds on what a cut may ask for. They run where the spec checks run — before the write and
/// before every compute — so a design file holding an out-of-bound value is refused on the path
/// that would use it, and the background regeneration inherits the same bounds. The maths itself
/// stays in solidcore: these are the model's choices about what a toolpath may ask a machine for.
/// The work the bounds cannot see — the region's size over the tool's diameter — is bounded at
/// compute time instead ([`MAX_MOVES`]).
///
/// The inputs are the ones the checks that ran before refuse otherwise: `depth` and `pass_depth`
/// finite and above 0 (the tool's and the spec's own checks), so the count below is finite.
fn bounded(depth: f64, pass_depth: f64, ramp_angle_deg: f64, allowance: f64) -> Result<(), RoutingError> {
    let passes = pass_count(depth, pass_depth);
    if passes > MAX_PASSES {
        return err(format!(
            "the cut is {depth} mm deep and the tool takes {pass_depth} mm a pass: that is {passes} passes, more than the {MAX_PASSES} a toolpath may ask for; give the tool a deeper pass or cut shallower"
        ));
    }
    if ramp_angle_deg != 0.0 && !(MIN_RAMP_ANGLE_DEG..=MAX_RAMP_ANGLE_DEG).contains(&ramp_angle_deg) {
        return err(format!(
            "the ramp angle is {ramp_angle_deg} degrees: it is 0 (a plunge) or between {MIN_RAMP_ANGLE_DEG} and {MAX_RAMP_ANGLE_DEG}; outside that it cuts something other than asked"
        ));
    }
    if allowance.abs() > MAX_ALLOWANCE_MM {
        return err(format!(
            "the allowance is {allowance} mm: an allowance is at most {MAX_ALLOWANCE_MM} mm in size; a larger one cuts far outside the part"
        ));
    }
    Ok(())
}

/// The kind's parameters checked before anything is saved, as the operation would check them:
/// the tool under the operation's name, the spec, and the bounds on what a cut may ask for
/// ([`bounded`]). A design file is hostile input: a kind it holds is refused here, never
/// panicked on.
pub fn check(kind: &Kind) -> Result<(), RoutingError> {
    match kind {
        Kind::Profile(p) => {
            p.tool.validate("profile")?;
            spec_profile(p, &[], &[]).validate().map_err(|e| RoutingError(e.to_string()))?;
            bounded(p.depth, p.tool.pass_depth, p.ramp_angle_deg, p.allowance)?;
            distances(&[
                ("start_depth", p.start_depth),
                ("lead_length", p.lead_length),
                ("lead_radius", p.lead_radius),
                ("overcut", p.overcut),
                ("ramp_distance", p.ramp_distance),
            ])?;
            if !(0.0..=90.0).contains(&p.lead_angle_deg) {
                return err(format!("the lead angle is {} degrees: it is between 0 and 90", p.lead_angle_deg));
            }
            CurvePoint::check_all(&p.start_points)?;
            CurvePoint::check_all(&p.tab_points)?;
            set_passes_within(p.passes, p.pass_count, &p.pass_depths)?;
        }
        Kind::Pocket(p) => {
            p.tool.validate("pocket")?;
            spec_pocket(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            set_passes_within(p.passes, p.pass_count, &p.pass_depths)?;
            bounded(p.depth, p.tool.pass_depth, p.ramp_angle_deg, p.allowance)?;
            distances(&[("start_depth", p.start_depth), ("ramp_distance", p.ramp_distance)])?;
            more_tools_within(&p.more_tools)?;
            if p.rest_from.is_some() && !p.more_tools.is_empty() {
                return err("a finishing pocket cuts with one tool: make another finishing pocket after it for the next");
            }
            for t in &p.more_tools {
                t.validate("pocket")?;
                PocketSpec { tool: tool_spec(t), ..spec_pocket(p) }.validate().map_err(|e| RoutingError(e.to_string()))?;
                bounded(p.depth, t.pass_depth, p.ramp_angle_deg, p.allowance)?;
            }
        }
        Kind::Drill(p) => check_drilling(p)?,
        Kind::DrillBank(p) => {
            check_drilling(&p.drilling())?;
            p.spec(spec_drill(&p.drilling())).validate().map_err(|e| RoutingError(e.to_string()))?;
        }
        Kind::Rounding(p) => p.check()?,
        Kind::DragKnife(p) => {
            p.tool.validate("drag knife")?;
            if p.tool.kind != ToolKind::DragKnife {
                return err("a drag knife toolpath is cut with a drag knife: its blade swivels to follow the cut");
            }
            if !(p.overcut >= p.tool.blade_offset && p.overcut.is_finite()) {
                return err(format!(
                    "the overcut must be at least the blade offset ({} mm), or a closed shape's start isn't cut through",
                    p.tool.blade_offset
                ));
            }
            spec_drag(p).validate(false).map_err(|e| RoutingError(e.to_string()))?;
            distances(&[("start_depth", p.start_depth)])?;
        }
        Kind::KeyholeSlot(p) => {
            p.tool.validate("keyhole slot")?;
            if p.tool.kind != ToolKind::Keyhole {
                return err("a keyhole slot is cut with a keyhole bit: its head undercuts the slot a screw head hangs in");
            }
            spec_keyhole(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            distances(&[("start_depth", p.start_depth)])?;
        }
        Kind::Chamfer(p) => {
            p.tool.validate("chamfer")?;
            distances(&[("start_depth", p.start_depth)])?;
            if p.size_by == ChamferSize::Depth {
                distances(&[("depth", p.depth)])?;
            }
            step_within(p.step)?;
            if p.tool.kind == ToolKind::BallNose {
                // A ball nose's passes come down the face a stepover apart.
                let spec = spec_ball_chamfer(p);
                spec.validate().map_err(|e| RoutingError(e.to_string()))?;
                let face = (spec.depth() + spec.overcut) / cad_geom::det::cos(spec.angle_deg.to_radians());
                passes_within(pass_count(face, spec.stepover) + 1, "passes", "give the tool a wider stepover or cut narrower")?;
            } else {
                let spec = spec_chamfer(p);
                spec.validate().map_err(|e| RoutingError(e.to_string()))?;
                passes_within(
                    pass_count(chamfer_depth(&spec) + spec.overcut, p.tool.pass_depth),
                    "passes",
                    "give the tool a deeper pass or cut narrower",
                )?;
            }
        }
        Kind::QuickEngrave(p) => {
            p.tool.validate("quick engrave")?;
            distances(&[("start_depth", p.start_depth)])?;
            if p.diamond_drag {
                if p.tool.kind != ToolKind::VBit {
                    return err("a diamond drag is a V-bit: its tip angle and tip diameter give the line");
                }
                if !(p.tool.tip_diameter > 0.0) {
                    return err("a diamond drag's tip diameter is the line's width, so it must be above 0");
                }
                if !(p.drag_pressure >= MIN_DRAG_PRESSURE_MM && p.drag_pressure <= MAX_DRAG_PRESSURE_MM) {
                    return err(format!(
                        "the diamond drag's pressure must be from {MIN_DRAG_PRESSURE_MM} to {MAX_DRAG_PRESSURE_MM} mm below the top"
                    ));
                }
                if p.fill != Fill::None {
                    return err("a diamond drag scratches the lines only: set the fill to none");
                }
            }
            let spec = spec_engrave(p);
            spec.validate().map_err(|e| RoutingError(e.to_string()))?;
            if p.fill != Fill::None {
                step_within(p.step)?;
                let spacing = p.fill_stepover * solidcore_toolpath::cut_width(&spec.tool, spec.v.as_ref(), spec.depth);
                if !(spacing >= MIN_FILL_SPACING_MM) {
                    return err(format!(
                        "the fill's rows would be {spacing} mm apart, closer than {MIN_FILL_SPACING_MM} mm; engrave deeper, with a wider tool, or a wider fill step-over"
                    ));
                }
            }
        }
        Kind::Fluting(p) => {
            p.tool.validate("fluting")?;
            distances(&[("start_depth", p.start_depth)])?;
            spec_flute(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            step_within(p.step)?;
        }
        Kind::Prism(p) => {
            p.tool.validate("prism")?;
            distances(&[("start_depth", p.start_depth)])?;
            spec_prism(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            step_within(p.step)?;
            if p.height > 0.0 {
                passes_within(pass_count(p.height, p.tool.pass_depth), "passes", "give the tool a deeper pass or a lower prism")?;
            }
        }
        Kind::ThreadMill(p) => {
            p.tool.validate("thread milling")?;
            distances(&[("start_depth", p.start_depth)])?;
            spec_thread(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            not_negative(&[
                ("major_diameter", p.major_diameter),
                ("thread_depth", p.thread_depth),
                ("min_diameter", p.min_diameter),
                ("max_diameter", p.max_diameter),
            ])?;
            let turns = (p.length / p.pitch).ceil().max(1.0) as usize;
            let all = turns.saturating_mul(p.radial_passes);
            if all > MAX_THREAD_TURNS {
                return err(format!(
                    "the thread is {turns} turns over {} radial passes, {all} in all, more than the {MAX_THREAD_TURNS} a toolpath may ask for; use fewer radial passes, a coarser pitch or a shorter thread",
                    p.radial_passes
                ));
            }
        }
        Kind::Vcarve { params, v_tool, clear_tool } => check_vcarve(params, v_tool, clear_tool.as_ref(), params.max_depth)?,
        Kind::Inlay { inlay: ip, params, v_tool, clear_tool, part } => {
            // The inlay's own parameter check, before any shape (no shapes: nothing is carved).
            distances(&[("pocket_start_depth", ip.pocket_start_depth)])?;
            inlay(&[], &spec_inlay(ip, None), &spec_vcarve(params, v_tool, clear_tool.as_ref(), &[])).map_err(|e| RoutingError(e.to_string()))?;
            // A plug cut beside its pocket shares its sheet: run out to the edges, it would clear
            // the pocket away.
            if ip.plug_to_edge && *part == InlayPart::Both {
                return err(
                    "the plug's background can run to the sheet's edges only when the plug is cut on its own sheet: set the part to the plug (male), or turn off running it to the edges",
                );
            }
            // No margin: nothing round the plug to clear, and the clearing would run along the
            // plug's own edge.
            if *part != InlayPart::Female && !ip.plug_to_edge && !(ip.margin > 0.0) {
                return err(
                    "the margin round the plug is 0: its background has nothing to clear round the plug, which then cannot be cut free; give it a margin wider than the clearing tool",
                );
            }
            // The plug's background must be cleared flat around it: an uncut background keeps the
            // plug from seating in the pocket.
            if *part != InlayPart::Female && clear_tool.is_none() {
                return err(
                    "the plug (male) needs a flat end mill to clear its background (a clearing tool); without it the uncut background keeps the plug from seating",
                );
            }
            check_vcarve(params, v_tool, clear_tool.as_ref(), ip.pocket_depth.max(ip.male_depth))?;
        }
        Kind::Texture(p) => {
            p.tool.validate("texture")?;
            spec_texture(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            distances(&[("start_depth", p.start_depth)])?;
        }
        Kind::Moulding(p) => {
            p.tool.validate("molding finish")?;
            if !matches!(p.tool.kind, ToolKind::BallNose | ToolKind::TaperedBallNose) {
                return err("a molding is finished with a ball nose or a tapered ball nose: a flat end mill leaves steps in the curve");
            }
            if let Some(t) = &p.rough_tool {
                t.validate("molding roughing")?;
                if !matches!(t.kind, ToolKind::EndMill | ToolKind::BallNose) {
                    return err("a molding is roughed with a flat end mill or a ball nose");
                }
            }
            // No section is no fault in the settings: a template's moulding has none until one is
            // picked, and computing it asks for one.
            if !(p.stepover > 0.0 && p.stepover <= 1.0) {
                return err("the finishing stepover must be above 0 and at most 1 (a share of the tool's diameter)");
            }
            if !(p.resolution >= 0.0 && p.resolution.is_finite()) {
                return err("the resolution must be 0 (chosen for you) or a size in mm");
            }
            distances(&[("allowance", p.allowance), ("start_depth", p.start_depth)])?;
            step_within(p.step)?;
        }
        Kind::SketchCarve(p) => {
            p.tool.validate("sketch carving")?;
            spec_sketch(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            distances(&[("start_depth", p.start_depth)])?;
        }
        Kind::StraightInlay { inlay: ip, pocket: p, part } => {
            if p.tool.kind != ToolKind::EndMill || p.more_tools.iter().any(|t| t.kind != ToolKind::EndMill) {
                return err(
                    "a straight inlay is cut with flat end mills: a rounded bottom edge would keep the plug from seating on the pocket's floor",
                );
            }
            // The pocket, and the plug's background, which is a pocket as deep as the plug is tall.
            check(&Kind::Pocket(p.clone()))?;
            check(&Kind::Pocket(plug_pocket(ip, p)))?;
            if p.allowance != 0.0 {
                return err(format!(
                    "the allowance is {} mm: a straight inlay leaves none, as it would leave the pocket that much smaller and the plug that much bigger",
                    p.allowance
                ));
            }
            distances(&[("clearance", ip.clearance), ("plug_height", ip.plug_height), ("margin", ip.margin)])?;
            if !(ip.plug_height >= p.depth) {
                return err(format!(
                    "the plug is {} mm tall and the pocket {} mm deep: the plug must be at least as tall, to reach the pocket's floor",
                    ip.plug_height, p.depth
                ));
            }
            // The tool goes round the plug in its margin: one no wider than the tool can't be cleared.
            let tool = kind.tools().iter().map(|t| t.diameter).fold(f64::INFINITY, f64::min);
            if *part != InlayPart::Female && !ip.plug_to_edge && !(ip.margin > tool) {
                return err(format!(
                    "the {} mm margin round the plug is not wider than the {tool} mm tool, which could not go round the plug: give it a wider margin",
                    ip.margin
                ));
            }
            if ip.plug_to_edge && *part == InlayPart::Both {
                return err(
                    "the plug's background can run to the sheet's edges only when the plug is cut on its own sheet: set the part to the plug (male), or turn off running it to the edges",
                );
            }
        }
        Kind::Roughing3d(p) => {
            p.tool.validate("3D roughing")?;
            cutter(&p.tool).validate("3D roughing").map_err(|e| RoutingError(e.to_string()))?;
            spec_source(&p.source, &Setup::default()).check().map_err(|e| RoutingError(e.to_string()))?;
            relief_numbers(p.tool.stepover, p.allowance, &[p.tool.pass_depth, p.ramp_angle_deg])?;
            resolution_within(p.source.resolution)?;
            if !(p.tool.pass_depth > 0.0) {
                return Err(RoutingError(ReliefOpError::StepdownNotPositive.to_string()));
            }
            spec_rough(p, None).validate().map_err(|e| RoutingError(e.to_string()))?;
            boundary_within(p.boundary_offset)?;
            // The pass count is the model's depth over the step-down, known once it is read
            // ([`compute`]); the ramp and the allowance are bounded here, as the 2D kinds' are.
            bounded(p.tool.pass_depth, p.tool.pass_depth, p.ramp_angle_deg, p.allowance)?;
            if let Some(img) = &p.image {
                check_relief(img, p.source.top_offset)?;
                // An image's depth is known before it is read: its levels are bounded here.
                bounded(img.depth + p.source.top_offset, p.tool.pass_depth, p.ramp_angle_deg, p.allowance)?;
            }
        }
        Kind::Finishing3d(p) => {
            p.tool.validate("3D finishing")?;
            cutter(&p.tool).validate("3D finishing").map_err(|e| RoutingError(e.to_string()))?;
            spec_source(&p.source, &Setup::default()).check().map_err(|e| RoutingError(e.to_string()))?;
            relief_numbers(p.tool.stepover, p.allowance, &[p.tolerance])?;
            resolution_within(p.source.resolution)?;
            if !(p.tolerance >= 0.0) {
                return err(format!("the tolerance is {} mm: it must be 0 or more", p.tolerance));
            }
            spec_finish(p, None).validate().map_err(|e| RoutingError(e.to_string()))?;
            boundary_within(p.boundary_offset)?;
            distances(&[("least_detail", p.least_detail), ("rest_offset", p.rest_offset)])?;
            more_tools_within(&p.more_tools)?;
            for t in &p.more_tools {
                t.validate("3D finishing")?;
                cutter(t).validate("3D finishing").map_err(|e| RoutingError(e.to_string()))?;
                relief_numbers(t.stepover, p.allowance, &[])?;
            }
            bounded(1.0, 1.0, 0.0, p.allowance)?;
            if let Some(img) = &p.image {
                check_relief(img, p.source.top_offset)?;
            }
        }
        Kind::PhotoVcarve(p) => {
            p.tool.validate("Photo V-carve")?;
            distances(&[("start_depth", p.start_depth)])?;
            check_photo(p)?;
        }
        Kind::LaserPicture(p) => {
            if p.tool.kind != ToolKind::Laser {
                return err("laser picture: the tool must be a laser");
            }
            p.tool.validate("laser picture")?;
            check_place(&p.place)?;
            laser_overrides(p.power_pct, p.feed)?;
            let power = p.burning_tool().power_pct;
            if p.shading == PictureShading::Grayscale && !(0.0..=power).contains(&p.min_power_pct) {
                return err(format!("the lowest power is {} %: it must be between 0 and this toolpath's {power} %", p.min_power_pct));
            }
            spec_laser_picture(p).validate().map_err(|e| RoutingError(e.to_string()))?;
        }
        Kind::LaserProfile(p) => {
            // The spec carries no kind, so it lives here.
            if p.tool.kind != ToolKind::Laser {
                return err("laser profile: the tool must be a laser");
            }
            p.tool.validate("laser profile")?;
            spec_laser(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            // The allowance's bound, as [`bounded`] gives it: a laser has no depth, pass count or
            // ramp to bound, and the passes are the tool's (bounded by `Tool::validate`'s 100).
            if p.allowance.abs() > MAX_ALLOWANCE_MM {
                return err(format!(
                    "the allowance is {} mm: an allowance is at most {MAX_ALLOWANCE_MM} mm in size; a larger one cuts far outside the part",
                    p.allowance
                ));
            }
            distances(&[("lead_length", p.lead_length), ("lead_radius", p.lead_radius), ("overcut", p.overcut)])?;
            if !(0.0..=90.0).contains(&p.lead_angle_deg) {
                return err(format!("the lead angle is {} degrees: it is between 0 and 90", p.lead_angle_deg));
            }
            laser_overrides(p.power_pct, p.feed)?;
        }
    }
    Ok(())
}

/// A laser toolpath's power and feed over the tool's: 0 leaves the tool's own, and the rest are the
/// tool's bounds (`Tool::validate`'s), so an override can't be looser.
fn laser_overrides(power_pct: f64, feed: f64) -> Result<(), RoutingError> {
    if power_pct != 0.0 && !(power_pct > 0.0 && power_pct <= 100.0) {
        return err(format!("the power is {power_pct}: give a power above 0 and at most 100, or 0 for the tool's own"));
    }
    if feed != 0.0 && !(feed > 0.0 && feed.is_finite()) {
        return err(format!("the feed is {feed}: give a feed above 0, or 0 for the tool's own"));
    }
    Ok(())
}

/// An image's placement, checked before the picture is read: the operation's own checks
/// (`ImagePlace::check`) need the picture's proportions, so a one-pixel stand-in, square, checks
/// the numbers it reads — the width above 0, every number finite — with its messages; the
/// picture itself is checked when it is read.
fn check_place(place: &ImagePlace) -> Result<(), RoutingError> {
    let square = Gray { w: 1, h: 1, px: vec![0] };
    spec_place(place).check(&square).map_err(|e| RoutingError(e.to_string()))
}

/// An image relief's placement and depth, and the top offset it is cut under, with the
/// operation's messages (`ImageRelief::heightmap`'s checks that need no picture).
fn check_relief(img: &ImageRelief, top_offset: f64) -> Result<(), RoutingError> {
    check_place(&img.place)?;
    if !(img.depth > 0.0) {
        return Err(RoutingError(ImageError::DepthNotPositive.to_string()));
    }
    if !(img.depth.is_finite() && top_offset.is_finite()) {
        return Err(RoutingError(ImageError::NotFinite.to_string()));
    }
    if top_offset < 0.0 {
        return Err(RoutingError(ImageError::TopOffsetNegative.to_string()));
    }
    Ok(())
}

/// Photo V-carve's numbers, checked before the picture is read with the operation's messages
/// (`photo_vcarve`'s checks that need no picture; the line count and the sample cap need its
/// size, and are checked as it is cut).
fn check_photo(p: &PhotoParams) -> Result<(), RoutingError> {
    check_place(&p.place)?;
    let spec = spec_photo(p);
    if !(spec.angle_deg > 0.0 && spec.angle_deg < 180.0) {
        return Err(RoutingError(ImageError::NotAVBit.to_string()));
    }
    if !(spec.line_spacing > 0.0) {
        return Err(RoutingError(ImageError::SpacingNotPositive.to_string()));
    }
    if ![spec.line_spacing, spec.max_depth, spec.min_depth, spec.lift_length, spec.black_depth()].iter().all(|v| v.is_finite()) {
        return Err(RoutingError(ImageError::NotFinite.to_string()));
    }
    if spec.min_depth < 0.0 || spec.min_depth > spec.black_depth() {
        return Err(RoutingError(ImageError::MinDepthOutOfRange.to_string()));
    }
    Ok(())
}

fn spec_place(p: &ImagePlace) -> SpecPlace {
    SpecPlace { width: p.width, height: p.height, x: p.x, y: p.y, invert: p.invert }
}

fn spec_laser_picture(p: &LaserPictureParams) -> LaserPictureSpec {
    LaserPictureSpec {
        place: spec_place(&p.place),
        line_spacing: p.line_spacing,
        line_angle_deg: p.line_angle_deg,
        shading: match p.shading {
            PictureShading::Grayscale => Shading::Grayscale,
            PictureShading::Dots => Shading::ErrorDiffusion,
            PictureShading::Pattern => Shading::Ordered,
        },
        // Dots burn at the toolpath's one power.
        min_power: if p.shading == PictureShading::Grayscale { p.min_power_pct / p.burning_tool().power_pct } else { 0.0 },
        overscan: p.overscan,
        both_ways: p.both_ways,
        skip_white: p.skip_white,
    }
}

fn spec_photo(p: &PhotoParams) -> PhotoSpec {
    let direction = match p.direction {
        LineDir::X => SpecLineDir::X,
        LineDir::Y => SpecLineDir::Y,
        LineDir::Angle => SpecLineDir::Angle,
        LineDir::Follow => SpecLineDir::Follow,
    };
    PhotoSpec {
        angle_deg: p.tool.angle_deg,
        place: spec_place(&p.place),
        line_spacing: p.line_spacing,
        max_depth: p.max_depth,
        min_depth: p.min_depth,
        direction,
        lift_length: p.lift_length,
        line_angle_deg: p.line_angle_deg,
        cross_hatch: p.cross_hatch,
        guide: Vec::new(),
    }
}

/// A picture toolpath turned over for side 2: the picture mirrored and its place moved to the
/// turned-over rectangle (solidcore's `TurnOver::picture`), so the cut lands where the machine
/// sees the drawn picture once the material is turned. Any other kind comes back as it was.
pub fn turned_picture(kind: &Kind, gray: &Gray, turn: TurnOver) -> (Kind, Gray) {
    let mut kind = kind.clone();
    let place = match &mut kind {
        Kind::Roughing3d(RoughParams { image: Some(img), .. }) | Kind::Finishing3d(FinishParams { image: Some(img), .. }) => &mut img.place,
        Kind::PhotoVcarve(p) => {
            // Grooves at an angle are mirrored with the picture.
            p.line_angle_deg = turn.angle_deg(p.line_angle_deg);
            &mut p.place
        }
        Kind::LaserPicture(p) => {
            p.line_angle_deg = turn.angle_deg(p.line_angle_deg);
            &mut p.place
        }
        _ => return (kind, gray.clone()),
    };
    let (turned, at) = turn.picture(gray, &spec_place(place));
    place.x = at.x;
    place.y = at.y;
    (kind, turned)
}

/// An image relief as the cut sees it: the picture's height map at the toolpath's sampling and the
/// Job Setup's resolution, white at the material top (less the top offset) and black the relief's
/// depth below it, the stock around it at that depth.
fn image_map(img: &ImageRelief, source: &ReliefSource, gray: &Gray, setup: &Setup, diameter: f64) -> Result<Heightmap, RoutingError> {
    let relief = SpecRelief { place: spec_place(&img.place), depth: img.depth };
    relief.heightmap(gray, source.resolution, spec_source(source, setup).detail, source.top_offset, diameter).map_err(|e| RoutingError(e.to_string()))
}

/// A 3D toolpath's own sampling spacing: 0 (automatic) or no finer than [`MIN_STEP_MM`], as a
/// flattening step is. The sample count is capped either way; this keeps a spacing asked for
/// from meaning something other than what it says.
fn resolution_within(resolution: f64) -> Result<(), RoutingError> {
    if resolution == 0.0 {
        return Ok(());
    }
    if !(resolution.is_finite() && resolution >= MIN_STEP_MM) {
        return err(format!("the resolution is {resolution} mm: 0 (automatic) or at least {MIN_STEP_MM} mm"));
    }
    Ok(())
}

/// The 3D operations' own checks on their numbers, with their messages: the step-over a
/// fraction above 0 and at most 1, the allowance 0 or more, and every number finite.
fn relief_numbers(stepover: f64, allowance: f64, others: &[f64]) -> Result<(), RoutingError> {
    if !(stepover > 0.0 && stepover <= 1.0) {
        return Err(RoutingError(ReliefOpError::StepoverOutOfRange.to_string()));
    }
    if !(allowance.is_finite() && others.iter().all(|v| v.is_finite())) {
        return Err(RoutingError(ReliefOpError::NotFinite.to_string()));
    }
    if allowance < 0.0 {
        return Err(RoutingError(ReliefOpError::AllowanceNegative.to_string()));
    }
    Ok(())
}

/// Where to read the body for a 3D toolpath: the grid over its box (`min`, `max`, model
/// coordinates), as fine as the kind's resolution and tool ask, at most
/// [`solidcore_toolpath::MAX_SAMPLES`] points. The caller reads the body's top at each point and
/// hands the samples back as [`Geometry::Model`].
pub fn model_grid(kind: &Kind, min: [f64; 3], max: [f64; 3], setup: &Setup) -> Result<GridSpec, RoutingError> {
    let (source, diameter) = kind.relief().ok_or_else(|| RoutingError(format!("a {} is not cut from a body", kind.label())))?;
    spec_source(source, setup).grid(min, max, diameter).map_err(|e| RoutingError(e.to_string()))
}

/// Operations computed while the toolpath had another name, under `name`: what each says after the
/// toolpath's own name (clearing, an inlay's pocket or plug, a molding's roughing and finishing) is
/// kept. The last is named after the toolpath alone, an inlay's after it and its part, a molding's
/// after it and its finishing.
pub fn renamed(kind: &Kind, ops: &[Op], name: &str) -> Vec<Op> {
    let last = ops.last().map_or("", |op| op.name.as_str());
    let part = match kind {
        Kind::Inlay { .. } | Kind::StraightInlay { .. } => last.strip_suffix(" - plug").or_else(|| last.strip_suffix(" - pocket")),
        Kind::Moulding(_) => last.strip_suffix(" (finishing)"),
        _ => None,
    };
    let was = part.unwrap_or(last);
    let named = |op: &Op| match op.name.strip_prefix(was) {
        Some(rest) => Op { name: format!("{name}{rest}"), ..op.clone() },
        None => op.clone(),
    };
    ops.iter().map(named).collect()
}

/// The box a 3D toolpath's model fills as it is cut, seen from above, from the body's own box:
/// `source`'s scale grows it from the corner the cut grows it from. `turn` is the toolpath's, when
/// its side is turned over.
pub fn model_footprint(source: &ReliefSource, min: [f64; 3], max: [f64; 3], turn: Option<TurnOver>) -> ([f64; 3], [f64; 3]) {
    spec_source(source, &Setup::default()).footprint(min, max, turn)
}

/// The model as the cut sees it: the samples as heights below the material top, lowered by the
/// setup's model position and gap.
fn relief_map(source: &ReliefSource, m: &ModelSamples) -> Result<Heightmap, RoutingError> {
    let mut map = spec_source(source, &m.setup).heightmap(&m.grid, m.min, m.max, &m.samples).map_err(|e| RoutingError(e.to_string()))?;
    let gap = m.setup.model_gap_above(map.model_depth() - source.top_offset)?.unwrap_or(0.0);
    map.lower(gap);
    Ok(map)
}

/// Whether a kind may be laid onto a 3D model's surface: the 2D and V-carve kinds a sketch gives,
/// which cut down from the top. Not an inlay's plug, glued in flat, a prism, a thread, the laser,
/// or the kinds cut from a model or a picture already.
pub fn projects(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Profile(_) | Kind::Pocket(_) | Kind::Vcarve { .. } | Kind::Drill(_) | Kind::Chamfer(_) | Kind::QuickEngrave(_) | Kind::Fluting(_)
    )
}

/// A 2D or V-carve toolpath's operations laid onto a body's surface: each cutting move as far below
/// the surface under it as it was below the material's top. The surface is the body as a 3D
/// toolpath reads it (its top at the material's top, placed as the Job Setup places a model); where
/// the body is not, it is the material's top, and the cut is as drawn there.
pub fn projected(ops: Vec<Op>, m: &ModelSamples) -> Result<Vec<Op>, RoutingError> {
    let mut surface = relief_map(&ReliefSource::default(), m)?;
    for (z, sample) in surface.z.iter_mut().zip(&m.samples) {
        if sample.is_none() {
            *z = 0.0;
        }
    }
    surface.floor = 0.0;
    ops.into_iter()
        .map(|op| match surface.project(&op.toolpath) {
            Some(toolpath) => Ok(Op { toolpath, ..op }),
            None => err(format!("{}: laid onto the model, the cut needs too many moves: use a coarser modelling resolution", op.name)),
        })
        .collect()
}

/// The source as the maths reads it, with the Job Setup's modelling resolution as its detail. No
/// Job Setup: the standard.
fn spec_source(s: &ReliefSource, setup: &Setup) -> SpecSource {
    let detail = setup.job.map_or(1.0, |j| j.resolution.detail());
    SpecSource { scale: s.scale, z_scale: s.z_scale, top_offset: s.top_offset, resolution: s.resolution, detail }
}

/// The texture's parameters as the operation's spec.
fn spec_texture(p: &TextureParams) -> TextureSpec {
    TextureSpec {
        tool: cutter(&p.tool),
        depth: p.depth,
        length: p.length,
        spacing: p.spacing,
        spread: p.spread,
        angle_deg: p.angle_deg,
        seed: p.seed,
        step: p.step,
    }
}

/// A moulding's operations: the roughing, when it has a roughing tool, then the finish along the
/// rails. A note says how far past the section's foot the cut reaches.
fn moulding_ops(p: &MouldingParams, name: &str, geometry: &Geometry, stop: &dyn Fn() -> bool) -> Result<Vec<Op>, RoutingError> {
    let Geometry::Moulding { regions, lines, section } = geometry else {
        return err("a molding runs its section along sketch lines");
    };
    // Each loop of each shape is a rail: the outer ones anticlockwise and the holes clockwise, so the
    // shape is to their left and outside to their right.
    let mut rails: Vec<Rail> = Vec::new();
    for r in *regions {
        for (k, l) in r.loops().enumerate() {
            let mut points: Vec<Vec2> = l.iter().copied().collect();
            if (signed_area(&points) > 0.0) != (k == 0) {
                points.reverse();
            }
            rails.push(Rail { points, closed: true });
        }
    }
    rails.extend(lines.iter().map(|l| Rail { points: l.clone(), closed: false }));
    let spec = MouldingSpec {
        section: section.to_vec(),
        side: match p.side {
            MouldingSide::Outside => solidcore_toolpath::MouldingSide::Outside,
            MouldingSide::Inside => solidcore_toolpath::MouldingSide::Inside,
        },
        finish: cutter(&p.tool),
        resolution: p.resolution,
        stepover: p.stepover * p.tool.stepover_base(),
        step: p.step,
    };
    let fail = |e: solidcore_toolpath::MouldingError| RoutingError(e.to_string());
    let (map, shape) = moulding_map(&rails, &spec, stop).map_err(fail)?;
    let mut ops = Vec::new();
    if let Some(rough) = &p.rough_tool {
        passes_within(pass_count(map.model_depth(), rough.pass_depth), "levels", "give the roughing tool a deeper pass")?;
        let rs =
            RoughSpec { tool: cutter(rough), stepover: rough.stepover, stepdown: rough.pass_depth, allowance: p.allowance, ..RoughSpec::default() };
        let toolpath = roughing_until(&map, &rs, stop).map_err(|e| match e {
            // Too wide for the band between the section and the stock: say what to change.
            ReliefOpError::NothingBelowTop | ReliefOpError::NothingFits => RoutingError(format!(
                "the roughing tool, {}, fits nowhere in the molding's band: pick a narrower roughing tool, or none",
                rough.name()
            )),
            e => RoutingError(e.to_string()),
        })?;
        result_within(&toolpath)?;
        ops.push(Op { name: format!("{name} (roughing)"), tool: rough.clone(), toolpath });
    }
    let mut toolpath = moulding_finish(&rails, &spec, &map, &shape, stop).map_err(fail)?;
    let moves: usize = toolpath.passes.iter().map(|q| q.moves.len()).sum();
    if moves > MAX_MOVES {
        return err(format!(
            "the molding's finish is {moves} moves, more than the {MAX_MOVES} a toolpath may ask for: widen the finishing stepover or shorten the rail"
        ));
    }
    // The ball's centre stands past the foot by its radius and a sample of the map, and cuts a
    // radius beyond; past an open line's end it cuts a radius on, and the roughing a sample more.
    let r = p.tool.diameter / 2.0;
    let past = solidcore_toolpath::past_foot(r, map.d) + r;
    let ends = if lines.is_empty() { String::new() } else { format!(", and {:.2} mm past an open line's ends", r + map.d) };
    toolpath.notes.push(format!(
        "the cut reaches {past:.2} mm past the section's foot, the finishing tool's diameter and a little more, at the foot's depth, so the tool can finish it{ends}"
    ));
    ops.push(Op { name: format!("{name} (finishing)"), tool: p.tool.clone(), toolpath });
    if ops.len() == 1
        && let Some(op) = ops.first_mut()
    {
        op.name = name.to_string();
    }
    from_depth(ops, p.start_depth)
}

/// Sketch carving's parameters as the operation's spec: the hatching only when it is on.
fn spec_sketch(p: &SketchParams) -> SketchSpec {
    SketchSpec {
        tool: cutter(&p.tool),
        depth: p.depth,
        length: p.length,
        spacing: p.spacing,
        wander: p.wander,
        layers: p.layers,
        hatch: (p.hatch == SketchHatch::Across).then_some(Hatch { length: p.hatch_length, spacing: p.hatch_spacing, angle_deg: p.hatch_angle_deg }),
        spread: p.spread,
        seed: p.seed,
    }
}

/// The tool as the 3D maths reads it: its diameter and the shape of its end.
fn cutter(t: &Tool) -> Cutter {
    let shape = match t.kind {
        ToolKind::BallNose => CutterShape::Ball,
        ToolKind::BullNose => CutterShape::Bull { corner_radius: t.corner_radius },
        ToolKind::TaperedBallNose => CutterShape::TaperedBall { tip_radius: t.tip_radius, angle_deg: t.angle_deg },
        ToolKind::VBit => CutterShape::VBit { angle_deg: t.angle_deg, tip_diameter: t.tip_diameter },
        _ => CutterShape::Flat,
    };
    Cutter { diameter: t.diameter, shape }
}

fn spec_rough(p: &RoughParams, bounds: Option<Bounds>) -> RoughSpec {
    RoughSpec {
        tool: cutter(&p.tool),
        stepover: p.tool.stepover,
        stepdown: p.tool.pass_depth,
        allowance: p.allowance,
        ramp_angle_deg: p.ramp_angle_deg,
        pattern: match p.pattern {
            RoughPattern::Offset => solidcore_toolpath::RoughPattern::Offset,
            RoughPattern::Raster => solidcore_toolpath::RoughPattern::Raster,
            RoughPattern::Surface => solidcore_toolpath::RoughPattern::Surface,
        },
        raster_angle_deg: p.raster_angle_deg,
        edge_pass: edge_spec(p.edge_pass),
        each_area: p.depth_order == DepthOrder::EachArea,
        bounds,
    }
}

fn spec_finish(p: &FinishParams, bounds: Option<Bounds>) -> FinishSpec {
    let direction = match p.direction {
        RasterDir::X => SpecRasterDir::X,
        RasterDir::Y => SpecRasterDir::Y,
        RasterDir::Xy => SpecRasterDir::Xy,
        RasterDir::Angle => SpecRasterDir::Angle(p.raster_angle_deg),
    };
    FinishSpec {
        tool: cutter(&p.tool),
        stepover: p.tool.stepover,
        direction,
        allowance: p.allowance,
        tolerance: p.tolerance,
        pattern: match p.pattern {
            FinishPattern::Raster => solidcore_toolpath::FinishPattern::Raster,
            FinishPattern::Offset => solidcore_toolpath::FinishPattern::Offset,
        },
        cut: direction_spec(p.cut_direction),
        retract: p.retract,
        bounds,
        least_detail: p.least_detail,
        rest_margin: p.rest_offset,
    }
}

/// The plug's background as a pocket: as deep as the plug is tall, from the plug stock's top.
fn plug_pocket(ip: &StraightInlayParams, p: &PocketParams) -> PocketParams {
    PocketParams { depth: ip.plug_height, start_depth: 0.0, ..p.clone() }
}

/// Distances and depths that are 0 or more, and no larger than something physical.
fn distances(all: &[(&str, f64)]) -> Result<(), RoutingError> {
    match all.iter().find(|(_, v)| !(0.0..=MAX_DISTANCE_MM).contains(v)) {
        Some((name, v)) => err(format!("`{name}` is {v} mm: it must be 0 or more, and at most {MAX_DISTANCE_MM}")),
        None => Ok(()),
    }
}

fn boundary_within(offset: f64) -> Result<(), RoutingError> {
    if !(offset.abs() <= MAX_DISTANCE_MM) {
        return err(format!("the boundary offset is {offset} mm: it is at most {MAX_DISTANCE_MM} mm in size"));
    }
    Ok(())
}

fn more_tools_within(tools: &[Tool]) -> Result<(), RoutingError> {
    if tools.len() > MAX_MORE_TOOLS {
        return err(format!("a toolpath runs at most {MAX_MORE_TOOLS} tools after its first; this one has {}", tools.len()));
    }
    Ok(())
}

/// A V-carve's (or an inlay's) tools and parameters, and the passes its clearing may ask for
/// down to `depth`.
fn check_vcarve(params: &VCarveParams, v_tool: &Tool, clear_tool: Option<&Tool>, depth: f64) -> Result<(), RoutingError> {
    v_tool.validate("V-carve")?;
    if let Some(clear) = clear_tool {
        clear.validate("V-carve clearing")?;
    }
    if clear_tool.is_none() && !params.more_clear_tools.is_empty() {
        return err("the V-carve has more clearing tools and no first one: give `clear_tool`");
    }
    more_tools_within(&params.more_clear_tools)?;
    for t in &params.more_clear_tools {
        t.validate("V-carve clearing")?;
    }
    distances(&[("start_depth", params.start_depth), ("ramp_distance", params.ramp_distance)])?;
    if !params.clear_angle_deg.is_finite() {
        return err("the clearing's raster angle must be a finite number");
    }
    CurvePoint::check_all(&params.start_points)?;
    let spec = spec_vcarve(params, v_tool, clear_tool, &[]);
    spec.validate().map_err(|e| RoutingError(e.to_string()))?;
    step_within(params.step)?;
    if !(params.floor_ridge >= 0.0 && params.floor_ridge.is_finite()) {
        return err("floor_ridge must be 0 (no extra floor passes) or more");
    }
    passes_within(spec.floor_passes(), "floor passes", "allow a higher floor_ridge")?;
    if params.stepdown > 0.0 {
        passes_within(pass_count(depth, params.stepdown), "clearing layers", "clear in deeper layers")?;
    }
    Ok(())
}

/// Sizes where 0 means "none" or "work it out": a negative one is a mistake, not a smaller
/// "none" (the commands' contract says 0 or more, and the operations read anything at or below
/// 0 as unset, so it would cut as if the field were left out).
fn not_negative(sizes: &[(&str, f64)]) -> Result<(), RoutingError> {
    for (name, v) in sizes {
        if !(*v >= 0.0) {
            return err(format!("`{name}` is {v}: it must be 0 or more (0: none)"));
        }
    }
    Ok(())
}

/// Passes set by a count or a list within [`MAX_PASSES`]; the maths checks the rest. A choice that
/// does not read them leaves them unchecked.
fn set_passes_within(by: crate::ops::PassesBy, count: u32, each: &[f64]) -> Result<(), RoutingError> {
    match by {
        crate::ops::PassesBy::Count => passes_within(count as usize, "passes", "ask for fewer"),
        crate::ops::PassesBy::Each => passes_within(each.len(), "pass depths", "list fewer"),
        _ => Ok(()),
    }
}

/// A pass (or peck) count within [`MAX_PASSES`].
fn passes_within(passes: usize, what: &str, way_out: &str) -> Result<(), RoutingError> {
    if passes > MAX_PASSES {
        return err(format!("that is {passes} {what}, more than the {MAX_PASSES} a toolpath may ask for; {way_out}"));
    }
    Ok(())
}

/// A flattening or sampling step no finer than [`MIN_STEP_MM`].
fn step_within(step: f64) -> Result<(), RoutingError> {
    if !(step >= MIN_STEP_MM) {
        return err(format!("the step is {step} mm, finer than the {MIN_STEP_MM} mm a toolpath may ask for"));
    }
    Ok(())
}

/// A computed result within the work budget ([`MAX_MOVES`]): the kinds without a one-pass probe
/// are bounded by their inputs ([`check`]) and read against the budget once computed, so `paths`
/// and the regeneration never keep a result past it.
fn result_within(toolpath: &Toolpath) -> Result<(), RoutingError> {
    let moves: usize = toolpath.passes.iter().map(|pass| pass.moves.len()).sum();
    if moves > MAX_MOVES {
        return err(format!(
            "the cut is {moves} moves, more than the {MAX_MOVES} a toolpath may ask for; cut fewer shapes, with a larger tool or a coarser step"
        ));
    }
    Ok(())
}

/// The work budget ([`MAX_MOVES`]): `probe` is the same cut for a single pass, and every depth pass
/// cuts the same XY paths, so its move count times the pass count is what the cut asks for —
/// refused past the bound, before the rest is computed.
fn within_budget(probe: &Toolpath, passes: usize) -> Result<(), RoutingError> {
    let per_pass: usize = probe.passes.iter().map(|pass| pass.moves.len()).sum();
    let total = per_pass.saturating_mul(passes);
    if total > MAX_MOVES {
        let (asked, way_out) = if passes == 1 {
            (format!("the cut is {total} moves in one pass"), "cut with a larger tool or a wider step-over")
        } else {
            (
                format!("the cut is {per_pass} moves a pass over {passes} passes, {total} in all"),
                "cut with a larger tool, a wider step-over, or fewer passes",
            )
        };
        return err(format!("{asked}, more than the {MAX_MOVES} a toolpath may ask for; {way_out}"));
    }
    Ok(())
}

/// The kind's operations over the geometry its sources resolve to: one [`Op`] per operation the
/// kind makes, named for what it does (a single-operation kind takes the toolpath's name), each
/// carrying the tool the kind cuts with.
pub fn compute(kind: &Kind, name: &str, geometry: &Geometry) -> Result<Vec<Op>, RoutingError> {
    compute_until(kind, name, geometry, &|| false)
}

/// [`compute`], with a 3D toolpath asking `stop` as it goes whether to go on: it is refused once
/// `stop` says so. The other kinds are done before it is worth asking.
pub fn compute_until(kind: &Kind, name: &str, geometry: &Geometry, stop: &dyn Fn() -> bool) -> Result<Vec<Op>, RoutingError> {
    check(kind)?;
    match kind {
        Kind::Profile(p) => {
            let Outlines { regions, lines, starts, tabs } = geometry.outlines(kind.label())?;
            let spec = spec_profile(p, starts, tabs);
            let cut = |spec: &ProfileSpec| profile_lines(regions, lines, spec).map_err(|e| RoutingError(e.to_string()));
            let passes = depths_of(p.depth, p.tool.pass_depth, &spec.passes).len().max(1);
            // The work budget ([`MAX_MOVES`]): one pass answers for the whole, so the probe — the
            // same cut at a single pass, the tool's pass depth lifted to the full depth — is
            // computed first and its count read against the bound before the rest is. With a
            // single pass asked, the probe is the computation itself and its result is the answer.
            let mut probe = spec.clone();
            probe.tool.pass_depth = p.depth;
            probe.passes = Passes::Tool;
            let mut toolpath = match cut(&probe) {
                Ok(one) => {
                    within_budget(&one, passes)?;
                    if passes == 1 { one } else { cut(&spec)? }
                }
                // The probe cuts the whole depth in one pass, which a ramp sized for one pass of
                // the real cut may not reach: its refusal is the probe's, not the cut's, so the
                // real cut is computed and its result read against the budget instead.
                Err(_) if passes > 1 => {
                    let all = cut(&spec)?;
                    result_within(&all)?;
                    all
                }
                Err(e) => return Err(e),
            };
            // A picked line left open has no outside or inside: say where it is cut.
            if !lines.is_empty() && !matches!(p.side, Side::On) {
                let side = if matches!(p.side, Side::Inside) { "inside" } else { "outside" };
                let at = match p.open_side {
                    OpenSide::On => "on the line",
                    OpenSide::Left => "on its left",
                    OpenSide::Right => "on its right",
                };
                let what = if lines.len() == 1 {
                    "1 picked line is open, so it is".to_string()
                } else {
                    format!("{} picked lines are open, so they are", lines.len())
                };
                toolpath.warnings.push(format!("{what} cut {at}, as Open lines says, not {side}"));
            }
            from_depth(vec![Op { name: name.to_string(), tool: p.tool.clone(), toolpath }], p.start_depth)
        }
        Kind::Pocket(p) if p.rest_from.is_some() => {
            let regions = geometry.regions(kind.label())?;
            let earlier = match &p.after {
                Some(After::Pockets(earlier)) => earlier,
                Some(After::Refused(why)) => return Err(RoutingError(why.clone())),
                None => return err("a finishing pocket is computed in its job, which says what it finishes after"),
            };
            let before: Vec<PocketSpec> = earlier.iter().flat_map(earlier_specs).collect();
            let toolpath = pocket_after(regions, &before, &spec_pocket(p)).map_err(|e| RoutingError(e.to_string()))?;
            result_within(&toolpath)?;
            from_depth(within(vec![Op { name: name.to_string(), tool: p.tool.clone(), toolpath }])?, p.start_depth)
        }
        Kind::Pocket(p) => {
            let regions = geometry.regions(kind.label())?;
            let spec = spec_pocket(p);
            let more: Vec<ToolSpec> = p.more_tools.iter().map(tool_spec).collect();
            let cut = |spec: &PocketSpec, more: &[ToolSpec]| pocket_tools(regions, more, spec).map_err(|e| RoutingError(e.to_string()));
            let passes: Vec<usize> = kind.tools().iter().map(|t| depths_of(p.depth, t.pass_depth, &spec.passes).len().max(1)).collect();
            let most = passes.iter().copied().max().unwrap_or(1);
            // The work budget ([`MAX_MOVES`]), as for a profile: the probe first, the bound read
            // against it before the rest is computed.
            let whole = |t: &ToolSpec| ToolSpec { pass_depth: p.depth, ..*t };
            let probe = PocketSpec { tool: whole(&spec.tool), passes: Passes::Tool, ..spec.clone() };
            let cuts = match cut(&probe, &more.iter().map(whole).collect::<Vec<_>>()) {
                Ok(one) => {
                    for (t, n) in one.iter().zip(&passes) {
                        within_budget(t, *n)?;
                    }
                    if most == 1 { one } else { cut(&spec, &more)? }
                }
                // The probe cuts the whole depth in one pass, which a ramp sized for one pass of
                // the real cut may not reach: its refusal is the probe's, not the cut's, so the
                // real cut is computed and its result read against the budget instead.
                Err(_) if most > 1 => cut(&spec, &more)?,
                Err(e) => return Err(e),
            };
            from_depth(within(tool_ops(cuts, &kind.tools(), name, "clearing"))?, p.start_depth)
        }
        Kind::Drill(p) => {
            let circles = geometry.circles(kind.label())?;
            let ops = single(name, &p.tool, drill(circles, &spec_drill(p)).map_err(|e| RoutingError(e.to_string()))?)?;
            from_depth(ops, p.start_depth)
        }
        Kind::DrillBank(p) => {
            let circles = geometry.circles(kind.label())?;
            let drilled = drill_bank(circles, &p.spec(spec_drill(&p.drilling())));
            from_depth(single(name, &p.tool, drilled.map_err(|e| RoutingError(e.to_string()))?)?, p.start_depth)
        }
        Kind::Rounding(p) => {
            let Geometry::Blank(job) = geometry else { return err("rounding cuts the job's material") };
            single(name, &p.tool, rounding(&p.in_blank(*job)?).map_err(|e| RoutingError(e.to_string()))?)
        }
        Kind::DragKnife(p) => {
            let (paths, _) = geometry.lines(kind.label())?;
            let paths = in_order(paths, p.order, order_paths);
            // A drag knife cuts with the spindle off: a speed of 0 writes M5.
            let tool = Tool { rpm: 0.0, ..p.tool.clone() };
            let ops = single(name, &tool, drag_knife(&paths, &spec_drag(p)).map_err(|e| RoutingError(e.to_string()))?)?;
            from_depth(ops, p.start_depth)
        }
        Kind::KeyholeSlot(p) => {
            let circles = geometry.circles(kind.label())?;
            let ops = single(name, &p.tool, keyhole(circles, &spec_keyhole(p)).map_err(|e| RoutingError(e.to_string()))?)?;
            from_depth(ops, p.start_depth)
        }
        Kind::ThreadMill(p) => {
            let circles = in_order(geometry.circles(kind.label())?, p.order, order_circles);
            let ops = single(name, &p.tool, thread_mill(&circles, &spec_thread(p)).map_err(|e| RoutingError(e.to_string()))?)?;
            from_depth(ops, p.start_depth)
        }
        Kind::Chamfer(p) => {
            let regions = in_order(geometry.regions(kind.label())?, p.order, order_regions);
            let cut =
                if p.tool.kind == ToolKind::BallNose { ball_chamfer(&regions, &spec_ball_chamfer(p)) } else { chamfer(&regions, &spec_chamfer(p)) };
            let ops = single(name, &p.tool, cut.map_err(|e| RoutingError(e.to_string()))?)?;
            from_depth(ops, p.start_depth)
        }
        Kind::Prism(p) => {
            let regions = in_order(geometry.regions(kind.label())?, p.order, order_regions);
            let ops = single(name, &p.tool, prism(&regions, &spec_prism(p)).map_err(|e| RoutingError(e.to_string()))?)?;
            from_depth(ops, p.start_depth)
        }
        Kind::QuickEngrave(p) => {
            let (paths, regions) = geometry.lines(kind.label())?;
            // The fill reads the regions only when one is asked for.
            let regions: &[Region] = if p.fill == Fill::None { &[] } else { regions };
            let (paths, regions) = (in_order(paths, p.order, order_paths), in_order(regions, p.order, order_regions));
            // A diamond drag runs with the spindle off: a speed of 0 writes M5.
            let tool = if p.diamond_drag { Tool { rpm: 0.0, ..p.tool.clone() } } else { p.tool.clone() };
            let mut ops = single(name, &tool, quick_engrave(&paths, &regions, &spec_engrave(p)).map_err(|e| RoutingError(e.to_string()))?)?;
            if p.diamond_drag {
                let width = p.tool.tip_diameter;
                let deep = width / 2.0 / cad_geom::det::tan(p.tool.angle_deg.to_radians() / 2.0);
                for op in &mut ops {
                    op.toolpath.notes.push(format!(
                        "diamond drag: spindle off; the tip is pressed {} mm into its spring and scratches a line {} mm wide, about {} mm deep",
                        crate::tool::fmt_num(p.drag_pressure),
                        crate::tool::fmt_num(width),
                        crate::tool::fmt_num(deep)
                    ));
                }
            }
            // In a nose cone the cutter's reach past the nose sets the depth: say so where the
            // toolpath's notes are read.
            if p.nose_cone {
                for op in &mut ops {
                    op.toolpath.notes.push(format!(
                        "nose cone: set the cutter to stand {} mm out of the nose; the nose rides the top",
                        crate::tool::fmt_num(p.depth)
                    ));
                }
            }
            from_depth(ops, p.start_depth)
        }
        Kind::Fluting(p) => {
            let (paths, _) = geometry.lines(kind.label())?;
            let paths = in_order(paths, p.order, order_paths);
            let ops = single(name, &p.tool, flute(&paths, &spec_flute(p)).map_err(|e| RoutingError(e.to_string()))?)?;
            from_depth(ops, p.start_depth)
        }
        Kind::Vcarve { params, v_tool, clear_tool } => {
            let Outlines { regions, starts, .. } = geometry.outlines(kind.label())?;
            let spec = spec_vcarve(params, v_tool, clear_tool.as_ref(), starts);
            let result = vcarve_regions(regions, &spec).map_err(|e| RoutingError(e.to_string()))?;
            let mut ops = within(vcarve_ops(&result, params, params.max_depth, v_tool, clear_tool.as_ref(), name)?)?;
            let lost = starts.iter().filter(|s| s.is_none()).count();
            if let (true, Some(last)) = (params.start_at == StartAt::Picked && lost > 0, ops.last_mut()) {
                last.toolpath.warnings.push(format!("{lost} of the picked start points are gone with their curves: pick them again"));
            }
            if let Some(last) = ops.last_mut() {
                // With no clearing tool the V-bit runs down the middle of a wide shape once, at the
                // maximum depth, and what it can't reach on either side stays.
                if clear_tool.is_none() && result.stats.clamped_points > 0 {
                    last.toolpath.warnings.push(format!(
                        "part of the shape is wider than the V-bit cuts at the maximum depth of {} mm, and what it can't reach is left standing: add a clearing tool, or carve deeper",
                        crate::tool::fmt_num(params.max_depth)
                    ));
                }
                last.toolpath.notes.extend(flat_tip_note(v_tool));
            }
            from_depth(ops, params.start_depth)
        }
        Kind::Inlay { inlay: ip, params, v_tool, clear_tool, part } => {
            let regions = geometry.regions(kind.label())?;
            let sheet = match (ip.plug_to_edge, geometry) {
                (false, _) => None,
                (true, Geometry::OnSheet { sheet: Some(sheet), .. }) => Some(*sheet),
                (true, _) => {
                    return err(
                        "the plug's background runs to the sheet's edges, but the job's material has no size of its own (it fits the part): set its size and position in Job Setup",
                    );
                }
            };
            let (female, male) = inlay(regions, &spec_inlay(ip, sheet), &spec_vcarve(params, v_tool, clear_tool.as_ref(), &[]))
                .map_err(|e| RoutingError(e.to_string()))?;
            let pocket = || {
                let ops = vcarve_ops(&female, params, ip.pocket_depth, v_tool, clear_tool.as_ref(), &format!("{name} - pocket"))?;
                from_depth(ops, ip.pocket_start_depth)
            };
            let plug = || -> Result<Vec<Op>, RoutingError> {
                let mut ops = vcarve_ops(&male, params, ip.male_depth + ip.start_depth, v_tool, clear_tool.as_ref(), &format!("{name} - plug"))?;
                // The V-bit's pass alone: the clearing tool reached none of the background.
                if let [carve] = ops.as_mut_slice() {
                    carve.toolpath.warnings.push(
                        "the clearing tool does not fit round the plug, so its background is left standing and the plug cannot seat: give a wider margin or a smaller clearing tool"
                            .into(),
                    );
                }
                // Run out to the sheet's edges, the clearing tool must still get between the plug
                // and the nearest edge.
                if let (Some((lo, hi)), Some(tool), Some(last)) = (sheet, clear_tool.as_ref(), ops.last_mut()) {
                    let gap = inlay_sheet_gap(regions, (lo, hi));
                    if gap < tool.diameter {
                        last.toolpath.warnings.push(format!(
                            "the plug stands {gap:.2} mm from the sheet's edge, closer than the {:.2} mm clearing tool is wide: the background there is left standing and the plug cannot seat; move the shapes in from the edge",
                            tool.diameter
                        ));
                    }
                }
                if *part == InlayPart::Both {
                    // Cut in one place, the plug would cut away its own pocket: it goes beside it.
                    let dx = inlay_plug_shift(regions, ip.margin);
                    for op in &mut ops {
                        op.toolpath.shift(Vec3::new(dx, 0.0, 0.0));
                    }
                }
                Ok(ops)
            };
            within(match part {
                InlayPart::Female => pocket()?,
                InlayPart::Male => plug()?,
                InlayPart::Both => {
                    let mut ops = pocket()?;
                    ops.extend(plug()?);
                    ops
                }
            })
            .map(|mut ops| {
                if let Some(last) = ops.last_mut() {
                    last.toolpath.notes.extend(flat_tip_note(v_tool));
                }
                ops
            })
        }
        Kind::Texture(p) => {
            let regions = geometry.regions(kind.label())?;
            let mut cut = texture(regions, &spec_texture(p)).map_err(|e| RoutingError(e.to_string()))?;
            if let Some(w) = one_pass_deeper(p.depth, &p.tool) {
                cut.warnings.push(w);
            }
            from_depth(single(name, &p.tool, cut)?, p.start_depth)
        }
        Kind::Moulding(p) => moulding_ops(p, name, geometry, stop),
        Kind::SketchCarve(p) => {
            let (paths, _) = geometry.lines(kind.label())?;
            let paths = in_order(paths, p.order, order_paths);
            let mut cut = sketch_carve(&paths, &spec_sketch(p)).map_err(|e| RoutingError(e.to_string()))?;
            if let Some(w) = one_pass_deeper(p.depth, &p.tool) {
                cut.warnings.push(w);
            }
            from_depth(single(name, &p.tool, cut)?, p.start_depth)
        }
        Kind::StraightInlay { inlay: ip, pocket: p, part } => {
            let regions = geometry.regions(kind.label())?;
            let sheet = match (ip.plug_to_edge, geometry) {
                (false, _) => None,
                (true, Geometry::OnSheet { sheet: Some(sheet), .. }) => Some(*sheet),
                (true, _) => {
                    return err(
                        "the plug's background runs to the sheet's edges, but the job's material has no size of its own (it fits the part): set its size and position in Job Setup",
                    );
                }
            };
            // The walls' corners are as round as the smallest tool cuts them.
            let radius = kind.tools().iter().map(|t| t.diameter).fold(f64::INFINITY, f64::min) / 2.0;
            let with_plug = *part != InlayPart::Female;
            let spec = StraightInlaySpec { tool_radius: radius, clearance: ip.clearance, margin: ip.margin, sheet, with_plug, step: p.step };
            let cut = straight_inlay(regions, &spec).map_err(|e| RoutingError(e.to_string()))?;
            let pocket = || compute(&Kind::Pocket(p.clone()), &format!("{name} - pocket"), &Geometry::Regions(&cut.pocket));
            let plug = || -> Result<Vec<Op>, RoutingError> {
                let mut ops = compute(&Kind::Pocket(plug_pocket(ip, p)), &format!("{name} - plug"), &Geometry::Regions(&cut.background))?;
                if let (Some(gap), Some(last)) = (cut.narrow_gap, ops.last_mut()) {
                    last.toolpath.warnings.push(format!(
                        "two pieces of the plug stand {gap:.2} mm apart, closer than the {:.2} mm tool is wide: the background between them is left standing, and the plug cannot seat; move the shapes apart or use a smaller tool",
                        2.0 * radius
                    ));
                }
                if *part == InlayPart::Both {
                    // Cut in one place, the plug would cut away its own pocket: it goes beside it.
                    let dx = inlay_plug_shift(&cut.pocket, ip.margin);
                    for op in &mut ops {
                        op.toolpath.shift(Vec3::new(dx, 0.0, 0.0));
                    }
                }
                Ok(ops)
            };
            let mut ops = match part {
                InlayPart::Female => pocket()?,
                InlayPart::Male => plug()?,
                InlayPart::Both => {
                    let mut ops = pocket()?;
                    ops.extend(plug()?);
                    ops
                }
            };
            // What rounding took away from the drawing: both halves still fit, without it.
            if let (Some(first), true) = (ops.first_mut(), cut.dropped_shapes + cut.dropped_holes > 0) {
                first.toolpath.warnings.push(format!(
                    "shapes left out of the inlay: {}, and holes filled: {}, each narrower everywhere than the {:.2} mm tool: use a smaller tool to keep them",
                    cut.dropped_shapes,
                    cut.dropped_holes,
                    2.0 * radius
                ));
            }
            within(ops)
        }
        Kind::Roughing3d(p) => {
            let (map, bounds) = relief_of(kind, geometry)?;
            // The levels are the model's depth over the step-down: bounded as the 2D kinds' passes
            // are, now that the depth is known.
            passes_within(pass_count(map.model_depth(), p.tool.pass_depth), "levels", "give the tool a deeper pass")?;
            let toolpath = roughing_until(&map, &spec_rough(p, bounds), stop).map_err(|e| RoutingError(e.to_string()))?;
            result_within(&toolpath)?;
            Ok(vec![Op { name: name.to_string(), tool: p.tool.clone(), toolpath }])
        }
        Kind::Finishing3d(p) => {
            let (map, bounds) = relief_of(kind, geometry)?;
            let more: Vec<(Cutter, f64)> = p.more_tools.iter().map(|t| (cutter(t), t.stepover)).collect();
            let cuts = finishing_tools_until(&map, &more, &spec_finish(p, bounds), stop).map_err(|e| RoutingError(e.to_string()))?;
            within(tool_ops(cuts, &kind.tools(), name, "finishing"))
        }
        Kind::PhotoVcarve(p) => {
            let (gray, _, _) = geometry.image(kind.label())?;
            let guide = match geometry {
                Geometry::Image { guide, .. } => guide.to_vec(),
                _ => Vec::new(),
            };
            let mut toolpath = photo_vcarve(gray, &PhotoSpec { guide, ..spec_photo(p) }).map_err(|e| RoutingError(e.to_string()))?;
            toolpath.notes.extend(flat_tip_note(&p.tool));
            result_within(&toolpath)?;
            from_depth(vec![Op { name: name.to_string(), tool: p.tool.clone(), toolpath }], p.start_depth)
        }
        Kind::LaserPicture(p) => {
            // The maths bounds its own moves, far above what a cut may have.
            let (gray, _, _) = geometry.image(kind.label())?;
            let toolpath = laser_picture(gray, &spec_laser_picture(p), stop).map_err(|e| RoutingError(e.to_string()))?;
            Ok(vec![Op { name: name.to_string(), tool: p.burning_tool(), toolpath }])
        }
        Kind::LaserProfile(p) => {
            let regions = geometry.regions(kind.label())?;
            // The passes are the tool's (at most 100, `Tool::validate`'s bound), so the result is
            // read against the budget once computed, as the kinds without a depth-derived pass
            // count are. The maths reads the tool as saved: the kerf is the kerf, and this
            // toolpath's power and feed ride on the operation's tool, not the spec.
            let toolpath = laser_profile(regions, &spec_laser(p)).map_err(|e| RoutingError(e.to_string()))?;
            let mut tool = p.tool.clone();
            if p.power_pct > 0.0 {
                tool.power_pct = p.power_pct;
            }
            if p.feed > 0.0 {
                tool.feed = p.feed;
            }
            single(name, &tool, toolpath)
        }
    }
}

/// What a V-bit's flat tip does to a cut worked out for a pointed one, whose depth sets its width:
/// every cut comes out wider by the tip. `None` for a pointed bit.
fn flat_tip_note(tool: &Tool) -> Option<String> {
    (tool.kind == ToolKind::VBit && tool.tip_diameter > 0.0).then(|| {
        format!(
            "the V-bit's flat tip is {0} mm wide and the cut is worked out for a pointed one, so every cut comes out {0} mm wider: use a pointed V-bit",
            crate::tool::fmt_num(tool.tip_diameter)
        )
    })
}

/// The operations started `depth` below the material's top.
fn from_depth(mut ops: Vec<Op>, depth: f64) -> Result<Vec<Op>, RoutingError> {
    if depth > 0.0 {
        for op in &mut ops {
            op.toolpath.start_at(depth);
        }
    }
    Ok(ops)
}

/// What a toolpath cuts, in its order: as it was picked, the very same list.
fn in_order<'a, T: Clone>(all: &'a [T], order: CutOrder, put: impl Fn(&[T], solidcore_toolpath::CutOrder) -> Vec<T>) -> std::borrow::Cow<'a, [T]> {
    match order {
        CutOrder::AsSelected => std::borrow::Cow::Borrowed(all),
        other => std::borrow::Cow::Owned(put(all, order_spec(other))),
    }
}

/// Several tools' cuts as operations, each with its tool, in running order: the last is the
/// toolpath's own name, those before it named for what they do (`role`: "clearing" for a pocket's,
/// "finishing" for a 3D finish's bigger tools). A tool that cuts nothing makes none, and says so on
/// the last.
fn tool_ops(cuts: Vec<Toolpath>, tools: &[&Tool], name: &str, role: &str) -> Vec<Op> {
    let mut idle: Vec<String> = Vec::new();
    let mut ops: Vec<Op> = Vec::new();
    for (toolpath, tool) in cuts.into_iter().zip(tools) {
        if toolpath.passes.is_empty() {
            idle.extend(toolpath.notes);
        } else {
            ops.push(Op { name: name.to_string(), tool: (*tool).clone(), toolpath });
        }
    }
    let before = ops.len().saturating_sub(1);
    for (k, op) in ops.iter_mut().enumerate().take(before) {
        op.name = role_name(name, role, k, before);
    }
    if let Some(last) = ops.last_mut() {
        last.toolpath.notes.extend(idle);
    }
    ops
}

/// "<name> (<role>)", or with a number where several share the role.
fn role_name(name: &str, role: &str, k: usize, all: usize) -> String {
    if all == 1 { format!("{name} ({role})") } else { format!("{name} ({role} {})", k + 1) }
}

/// A 3D toolpath's height map and where its tool may go over it.
fn relief_of(kind: &Kind, geometry: &Geometry) -> Result<(Heightmap, Option<Bounds>), RoutingError> {
    let (source, image, boundary, offset, allowance) = match kind {
        Kind::Roughing3d(p) => (&p.source, &p.image, p.boundary, p.boundary_offset, p.allowance),
        Kind::Finishing3d(p) => (&p.source, &p.image, p.boundary, p.boundary_offset, p.allowance),
        _ => return err(format!("a {} is not cut from a model", kind.label())),
    };
    let tools = kind.tools();
    let widest = tools.iter().map(|t| t.diameter).fold(0.0, f64::max);
    let finest = tools.iter().map(|t| t.diameter).fold(f64::INFINITY, f64::min);
    // The map as it was read, and where on it the model is.
    let (map, shape, setup, outline) = match image {
        None => {
            let m = geometry.model(kind.label())?;
            let map = relief_map(source, m)?;
            let there = |i: usize, j: usize| m.samples.get(j * m.grid.nx + i).is_some_and(Option::is_some);
            let outline = if boundary == Boundary::Model { outline_of(&map, there) } else { Vec::new() };
            (map, m.shape.as_slice(), &m.setup, outline)
        }
        Some(img) => {
            let (gray, setup, shape) = geometry.image(kind.label())?;
            let map = image_map(img, source, gray, setup, finest)?;
            let outline = if boundary == Boundary::Model { vec![map_box(&map)] } else { Vec::new() };
            (map, shape, setup, outline)
        }
    };
    let room = widest + allowance.max(0.0) + 2.0 * map.d;
    let too_large = || RoutingError("the model's height map is too large to grow past its box".into());
    let regions = match boundary {
        // A picture's cut stays on the picture; a body's goes down beside it.
        Boundary::Around if image.is_some() => return Ok((map, None)),
        Boundary::Around => return Ok((map.with_border(room).ok_or_else(too_large)?, None)),
        Boundary::Model => outline,
        Boundary::Material => vec![setup.job.map_or_else(|| map_box(&map), |j| rectangle(j.x, j.y, j.x + j.width, j.y + j.height))],
        Boundary::Shape if shape.is_empty() => return err("the boundary follows a selected shape, and none is picked"),
        Boundary::Shape => shape.to_vec(),
    };
    // Grown until the tool can go wherever the boundary lets it.
    let past =
        |r: &Region| r.outer.iter().map(|q| (map.x0 - q.x).max(q.x - map.x_max()).max(map.y0 - q.y).max(q.y - map.y_max())).fold(0.0, f64::max);
    let grow = room.max(regions.iter().map(past).fold(0.0, f64::max) + offset.max(0.0) + room);
    let cells = |n: usize| n as f64 + 2.0 * (grow / map.d).ceil();
    if cells(map.nx) * cells(map.ny) > MAX_GROWN_SAMPLES {
        return err(
            "the boundary reaches too far past the model for how finely it is read: give a coarser resolution or a boundary nearer the model",
        );
    }
    let map = map.with_border(grow).ok_or_else(too_large)?;
    Ok((map, Some(Bounds { regions, offset })))
}

/// The most samples a map grown to its boundary may hold.
const MAX_GROWN_SAMPLES: f64 = 16_000_000.0;

fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Region {
    Region { outer: vec![Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)].into_iter().collect(), holes: Vec::new() }
}

fn map_box(m: &Heightmap) -> Region {
    rectangle(m.x0, m.y0, m.x_max(), m.y_max())
}

/// The five quantities the maths reads: the tool's cutting diameter, its deepest cut per pass, its
/// step-over as a width, and its two feeds. The tool kind's checks are the feature crate's
/// ([`Tool::validate`]); the toolpath holds the tool, so no library is read here.
pub(crate) fn tool_spec(t: &Tool) -> ToolSpec {
    ToolSpec { diameter: t.diameter, pass_depth: t.pass_depth, stepover_width: t.stepover_width(), feed: t.feed, plunge_feed: t.plunge_feed }
}

/// The profile parameters as the operation's spec: the same fields, the tool reduced to what the
/// maths reads.
fn spec_profile(p: &ProfileParams, starts: &[Option<Vec2>], tabs: &[Option<Vec2>]) -> ProfileSpec {
    ProfileSpec {
        v: (p.tool.kind == ToolKind::VBit).then(|| vbit_spec(&p.tool)),
        order: p.order.map(order_spec),
        start: start_spec(p.start_at),
        start_points: starts.to_vec(),
        lead: LeadSpec {
            shape: match p.lead {
                Lead::None => solidcore_toolpath::LeadShape::None,
                Lead::Straight => solidcore_toolpath::LeadShape::Straight,
                Lead::Arc => solidcore_toolpath::LeadShape::Arc,
            },
            length: p.lead_length,
            angle_deg: p.lead_angle_deg,
            radius: p.lead_radius,
            out: p.lead_out,
        },
        overcut: p.overcut,
        final_pass_reversed: p.final_pass_reversed,
        sharp_outside: p.sharp_outside_corners,
        // An end mill has no point to climb into a corner with; the form hides the setting.
        sharp_inside: p.sharp_inside_corners && p.tool.kind == ToolKind::VBit,
        ramp: match p.ramp {
            RampStyle::Smooth => solidcore_toolpath::RampShape::Along,
            RampStyle::Zigzag => solidcore_toolpath::RampShape::BackAndForth,
            RampStyle::Spiral => solidcore_toolpath::RampShape::Spiral,
        },
        ramp_distance: p.ramp_distance,
        ramp_on_lead: p.ramp_on_lead,
        placed_tabs: tabs.to_vec(),
        open_side: match p.open_side {
            OpenSide::On => solidcore_toolpath::OpenSide::On,
            OpenSide::Left => solidcore_toolpath::OpenSide::Left,
            OpenSide::Right => solidcore_toolpath::OpenSide::Right,
        },
        tool: tool_spec(&p.tool),
        depth: p.depth,
        side: match p.side {
            Side::Outside => solidcore_toolpath::Side::Outside,
            Side::Inside => solidcore_toolpath::Side::Inside,
            Side::On => solidcore_toolpath::Side::On,
        },
        direction: match p.direction {
            Direction::Climb => solidcore_toolpath::Direction::Climb,
            Direction::Conventional => solidcore_toolpath::Direction::Conventional,
        },
        allowance: p.allowance,
        ramp_angle_deg: p.ramp_angle_deg,
        // Tabs placed by hand take the place of the even ones.
        tabs: if tabs.is_empty() { p.tabs } else { 0 },
        tab_spacing: if tabs.is_empty() { p.tab_spacing } else { 0.0 },
        tab_shape: match p.tab_shape {
            TabShape::Flat => solidcore_toolpath::TabShape::Flat,
            TabShape::Ramped => solidcore_toolpath::TabShape::Ramped,
        },
        tab_avoid_corners: p.tab_avoid_corners,
        tab_length: p.tab_length,
        tab_thickness: p.tab_thickness,
        final_pass: p.final_pass,
        passes: p.passes.spec(p.pass_count, p.last_pass, &p.pass_depths),
        step: p.step,
    }
}

/// The laser parameters as the operation's spec: the same fields, the tool reduced to what the
/// maths reads, and the passes beside it.
fn spec_laser(p: &LaserParams) -> LaserSpec {
    LaserSpec {
        tool: tool_spec(&p.tool),
        passes: p.tool.laser_passes(),
        side: side_spec(p.side),
        allowance: p.allowance,
        order: match p.order {
            PassOrder::EachPass => solidcore_toolpath::PassOrder::EachPass,
            PassOrder::EachShape => solidcore_toolpath::PassOrder::EachShape,
        },
        bridges: p.bridges,
        bridge_spacing: p.bridge_spacing,
        bridge_length: p.bridge_length,
        bridge_avoid_corners: p.bridge_avoid_corners,
        step: p.step,
        lead: LeadSpec {
            shape: match p.lead {
                Lead::None => solidcore_toolpath::LeadShape::None,
                Lead::Straight => solidcore_toolpath::LeadShape::Straight,
                Lead::Arc => solidcore_toolpath::LeadShape::Arc,
            },
            length: p.lead_length,
            angle_deg: p.lead_angle_deg,
            radius: p.lead_radius,
            out: p.lead_out,
        },
        overcut: p.overcut,
        fill: match p.fill {
            LaserFill::None => solidcore_toolpath::LaserFill::None,
            LaserFill::Hatch => solidcore_toolpath::LaserFill::Hatch,
            LaserFill::CrossHatch => solidcore_toolpath::LaserFill::CrossHatch,
        },
        fill_spacing: p.fill_spacing,
        fill_angle_deg: p.fill_angle_deg,
        outline: !p.fill_only,
        overscan: p.overscan,
        repeats: p.repeats,
        start: start_spec(p.start_at),
    }
}

/// The pocket parameters as the operation's spec.
fn spec_pocket(p: &PocketParams) -> PocketSpec {
    PocketSpec {
        tool: tool_spec(&p.tool),
        depth: p.depth,
        style: style_spec(p.style),
        direction: direction_spec(p.direction),
        raster_angle_deg: p.raster_angle_deg,
        allowance: p.allowance,
        ramp_angle_deg: p.ramp_angle_deg,
        final_pass: p.final_pass,
        passes: p.passes.spec(p.pass_count, p.last_pass, &p.pass_depths),
        step: p.step,
        edge_pass: edge_spec(p.edge_pass),
        ramp_distance: p.ramp_distance,
        order: order_spec(p.order),
    }
}

/// What an earlier pocket cut, one spec for each of its tools: all but its last short of the walls
/// by its final pass too, the last going round them at its allowance with its final pass.
fn earlier_specs(e: &PocketParams) -> Vec<PocketSpec> {
    let tools: Vec<&Tool> = std::iter::once(&e.tool).chain(&e.more_tools).collect();
    let last = tools.len() - 1;
    let spec = spec_pocket(e);
    tools
        .iter()
        .enumerate()
        .map(|(k, t)| PocketSpec {
            tool: tool_spec(t),
            allowance: if k == last { e.allowance } else { e.allowance + e.final_pass },
            final_pass: if k == last { e.final_pass } else { 0.0 },
            ..spec.clone()
        })
        .collect()
}

fn style_spec(style: PocketStyle) -> solidcore_toolpath::PocketStyle {
    match style {
        PocketStyle::Offset => solidcore_toolpath::PocketStyle::Offset,
        PocketStyle::Raster => solidcore_toolpath::PocketStyle::Raster,
    }
}

fn edge_spec(edge: EdgePass) -> solidcore_toolpath::EdgePass {
    match edge {
        EdgePass::First => solidcore_toolpath::EdgePass::First,
        EdgePass::Last => solidcore_toolpath::EdgePass::Last,
        EdgePass::None => solidcore_toolpath::EdgePass::None,
    }
}

fn order_spec(order: CutOrder) -> solidcore_toolpath::CutOrder {
    match order {
        CutOrder::AsSelected => solidcore_toolpath::CutOrder::AsSelected,
        CutOrder::Optimized => solidcore_toolpath::CutOrder::Optimized,
        CutOrder::LeftToRight => solidcore_toolpath::CutOrder::LeftToRight,
        CutOrder::BottomToTop => solidcore_toolpath::CutOrder::BottomToTop,
        CutOrder::Grid => solidcore_toolpath::CutOrder::Grid,
    }
}

fn start_spec(start: StartAt) -> solidcore_toolpath::StartAt {
    use solidcore_toolpath::StartAt as Spec;
    match start {
        StartAt::Outline => Spec::Outline,
        StartAt::Nearest => Spec::Nearest,
        StartAt::BottomLeft => Spec::BottomLeft,
        StartAt::Bottom => Spec::Bottom,
        StartAt::BottomRight => Spec::BottomRight,
        StartAt::Left => Spec::Left,
        StartAt::Right => Spec::Right,
        StartAt::TopLeft => Spec::TopLeft,
        StartAt::Top => Spec::Top,
        StartAt::TopRight => Spec::TopRight,
        StartAt::Picked => Spec::Picked,
    }
}

/// Several operations within the work budget, all together.
fn within(ops: Vec<Op>) -> Result<Vec<Op>, RoutingError> {
    let all = Toolpath { passes: ops.iter().flat_map(|o| o.toolpath.passes.iter().cloned()).collect(), ..Toolpath::default() };
    result_within(&all)?;
    Ok(ops)
}

/// A V-carve result as operations: the clearing tool's, when there is one and something to clear,
/// each loop entered by a ramp down from the layer above (or the surface); then the V-bit's, at the
/// bit angle the carve was computed for. The clearing is named "<name> (clearing)" and comes first.
/// `depth` is the carve's deepest, for the layers.
fn vcarve_ops(
    result: &VCarveResult,
    params: &VCarveParams,
    depth: f64,
    v_tool: &Tool,
    clear_tool: Option<&Tool>,
    name: &str,
) -> Result<Vec<Op>, RoutingError> {
    let mut ops = Vec::new();
    let mut idle: Vec<String> = Vec::new();
    let tools: Vec<&Tool> = clear_tool.into_iter().chain(&params.more_clear_tools).collect();
    for (toolpath, tool) in result.cleared.iter().zip(tools) {
        if toolpath.passes.is_empty() {
            idle.extend(toolpath.notes.iter().cloned());
        } else {
            ops.push(Op { name: String::new(), tool: tool.clone(), toolpath: toolpath.clone() });
        }
    }
    let clearing = ops.len();
    for (k, op) in ops.iter_mut().enumerate() {
        op.name = role_name(name, "clearing", k, clearing);
    }
    if let (Some(clear), false) = (clear_tool, result.clearing.is_empty()) {
        let step = layer_step(depth, params.stepdown);
        let mut passes = Vec::with_capacity(result.clearing.len());
        for pass in &result.clearing {
            let z = pass.first().map_or(0.0, |q| q.z);
            let Some((start, moves)) = ramp_loop(pass, (z + step).min(0.0), params.ramp_angle_deg) else {
                return err(format!("{name}: a clearing loop's ramp could not be made"));
            };
            passes.push(Pass::cut(std::iter::once(start).chain(moves)));
        }
        ops.push(Op { name: format!("{name} (clearing)"), tool: clear.clone(), toolpath: Toolpath { passes, ..Toolpath::default() } });
    }
    let passes = result.passes.iter().map(|q| Pass::cut(q.iter().copied())).collect();
    ops.push(Op { name: name.to_string(), tool: v_tool.clone(), toolpath: Toolpath { passes, notes: idle, ..Toolpath::default() } });
    Ok(ops)
}

/// The V-carve parameters as the operation's spec: the clearing tool's diameter is the flat tool's
/// (none: 0, the V-bit alone), and the bit angle the V-bit's own.
///
/// One clearing tool going round in climb loops at the ramp's angle is cut as it always was;
/// anything else is cleared as a pocket.
fn spec_vcarve(p: &VCarveParams, v_tool: &Tool, clear_tool: Option<&Tool>, starts: &[Option<Vec2>]) -> VCarveSpec {
    let as_before = p.more_clear_tools.is_empty()
        && p.clear_style == PocketStyle::Offset
        && p.clear_direction == Direction::Climb
        && p.ramp_distance == 0.0
        && matches!(p.order, CutOrder::Optimized | CutOrder::AsSelected);
    let as_tool = |t: &Tool| ToolSpec {
        stepover_width: p.stepover * t.diameter,
        pass_depth: if p.stepdown > 0.0 { p.stepdown } else { f64::MAX },
        ..tool_spec(t)
    };
    let clearing = clear_tool.filter(|_| !as_before).map(|t| Clearing {
        pocket: PocketSpec {
            tool: as_tool(t),
            style: style_spec(p.clear_style),
            direction: direction_spec(p.clear_direction),
            raster_angle_deg: p.clear_angle_deg,
            ramp_angle_deg: p.ramp_angle_deg,
            ramp_distance: p.ramp_distance,
            step: p.step,
            ..PocketSpec::default()
        },
        more: p.more_clear_tools.iter().map(as_tool).collect(),
    });
    // The V-bit goes over the floor the smallest of them could not reach.
    let smallest = clear_tool.into_iter().chain(&p.more_clear_tools).map(|t| t.diameter).reduce(f64::min);
    VCarveSpec {
        order: order_spec(p.order),
        start: start_spec(p.start_at),
        start_points: starts.iter().flatten().copied().collect(),
        clearing,
        bit_angle_deg: v_tool.angle_deg,
        max_depth: p.max_depth,
        // An inlay sets its plug's.
        start_depth: 0.0,
        step: p.step,
        spur_len: p.spur_len,
        simplify_tol: p.simplify_tol,
        flat_tool_diameter: smallest.unwrap_or(0.0),
        stepover: p.stepover,
        stepdown: p.stepdown,
        floor_ridge: p.floor_ridge,
        ramp_angle_deg: p.ramp_angle_deg,
        sharpen_corners: p.sharpen_corners,
    }
}

/// The inlay parameters as the operation's spec.
fn spec_inlay(p: &InlayParams, sheet: Option<(Vec2, Vec2)>) -> InlaySpec {
    InlaySpec { pocket_depth: p.pocket_depth, start_depth: p.start_depth, male_depth: p.male_depth, margin: p.margin, sheet }
}

/// A single-operation kind's result as its one [`Op`], named after the toolpath, once it is within
/// the work budget.
fn single(name: &str, tool: &Tool, toolpath: Toolpath) -> Result<Vec<Op>, RoutingError> {
    result_within(&toolpath)?;
    Ok(vec![Op { name: name.to_string(), tool: tool.clone(), toolpath }])
}

/// A V-bit as the maths reads it: its angle, flat tip and depth per pass.
pub(crate) fn vbit_spec(t: &Tool) -> VBitSpec {
    VBitSpec { angle_deg: t.angle_deg, tip_diameter: t.tip_diameter, pass_depth: t.pass_depth }
}

fn side_spec(side: Side) -> solidcore_toolpath::Side {
    match side {
        Side::Outside => solidcore_toolpath::Side::Outside,
        Side::Inside => solidcore_toolpath::Side::Inside,
        Side::On => solidcore_toolpath::Side::On,
    }
}

fn direction_spec(direction: Direction) -> solidcore_toolpath::Direction {
    match direction {
        Direction::Climb => solidcore_toolpath::Direction::Climb,
        Direction::Conventional => solidcore_toolpath::Direction::Conventional,
    }
}

/// What a drilling's settings must hold to.
fn check_drilling(p: &DrillParams) -> Result<(), RoutingError> {
    p.tool.validate("drilling")?;
    spec_drill(p).validate().map_err(|e| RoutingError(e.to_string()))?;
    not_negative(&[("min_diameter", p.min_diameter), ("max_diameter", p.max_diameter)])?;
    distances(&[("start_depth", p.start_depth)])?;
    // Each hole is drilled in pecks: the depth over the peck (0: one go).
    if p.peck > 0.0 {
        passes_within(pass_count(p.depth, p.peck), "pecks", "drill deeper pecks or shallower")?;
    }
    Ok(())
}

/// The drilling parameters as the operation's spec.
fn spec_drill(p: &DrillParams) -> DrillSpec {
    DrillSpec {
        tool: tool_spec(&p.tool),
        depth: p.depth,
        peck: p.peck,
        full_retract: p.full_retract,
        retract_gap: p.retract_gap,
        dwell_s: p.dwell_s,
        dwell_each_peck: p.dwell_each_peck,
        min_diameter: p.min_diameter,
        max_diameter: p.max_diameter,
        order: order_spec(p.order),
    }
}

/// The drag knife's parameters as the operation's spec: the offset is the tool's.
fn spec_drag(p: &DragKnifeParams) -> DragKnifeSpec {
    DragKnifeSpec { offset: p.tool.blade_offset, depth: p.depth, swivel_angle_deg: p.swivel_angle_deg, overcut: p.overcut, passes: p.passes }
}

/// The keyhole slot's parameters as the operation's spec: the head's height is the bit's cutting
/// length.
fn spec_keyhole(p: &KeyholeParams) -> KeyholeSpec {
    KeyholeSpec {
        tool: tool_spec(&p.tool),
        head_height: p.tool.flute_length,
        depth: p.depth,
        length: p.length,
        angle_deg: p.angle_deg,
        order: order_spec(p.order),
    }
}

/// The thread-milling parameters as the operation's spec.
fn spec_thread(p: &ThreadParams) -> ThreadSpec {
    ThreadSpec {
        tool: tool_spec(&p.tool),
        pitch: p.pitch,
        length: p.length,
        internal: p.internal,
        right_hand: p.right_hand,
        major_diameter: p.major_diameter,
        thread_depth: p.thread_depth,
        radial_passes: p.radial_passes,
        min_diameter: p.min_diameter,
        max_diameter: p.max_diameter,
        fit_allowance: p.fit_allowance,
        direction: direction_spec(p.direction),
        tool_points: p.tool_points as usize,
        clear_first: p.clear_first,
    }
}

/// The chamfer parameters as the operation's spec: the V-bit as the maths reads it.
fn spec_chamfer(p: &ChamferParams) -> ChamferSpec {
    ChamferSpec {
        tool: vbit_spec(&p.tool),
        width: p.chamfer_width(),
        side: side_spec(p.side),
        direction: direction_spec(p.direction),
        step: p.step,
        overcut: p.overcut,
        line_at: line_at_spec(p.line_at),
    }
}

/// A ball nose's chamfer parameters as the operation's spec: the ball's radius, the face's angle,
/// and the tool's stepover down the face.
fn spec_ball_chamfer(p: &ChamferParams) -> BallChamferSpec {
    BallChamferSpec {
        radius: p.tool.radius(),
        angle_deg: p.angle_deg,
        stepover: p.tool.stepover_width(),
        width: p.chamfer_width(),
        side: side_spec(p.side),
        direction: direction_spec(p.direction),
        step: p.step,
        overcut: p.overcut,
        line_at: line_at_spec(p.line_at),
    }
}

fn line_at_spec(line: ChamferLine) -> LineAt {
    match line {
        ChamferLine::Bottom => LineAt::Bottom,
        ChamferLine::Top => LineAt::Top,
    }
}

/// The prism parameters as the operation's spec.
fn spec_prism(p: &PrismParams) -> PrismSpec {
    PrismSpec { tool: vbit_spec(&p.tool), height: p.height, direction: direction_spec(p.direction), step: p.step }
}

/// The quick-engrave parameters as the operation's spec: a V-bit's cone sizes the cut's width, any
/// other tool cuts its own diameter.
fn spec_engrave(p: &EngraveParams) -> EngraveSpec {
    EngraveSpec {
        tool: tool_spec(&p.tool),
        v: (p.tool.kind == crate::ToolKind::VBit).then(|| vbit_spec(&p.tool)),
        // A diamond drag goes once to its pressure.
        depth: if p.diamond_drag { p.drag_pressure } else { p.depth },
        fill: match p.fill {
            Fill::None => solidcore_toolpath::Fill::None,
            Fill::Offset => solidcore_toolpath::Fill::Offset,
            Fill::Raster => solidcore_toolpath::Fill::Raster,
            Fill::CrossHatch => solidcore_toolpath::Fill::CrossHatch,
        },
        fill_stepover: p.fill_stepover,
        raster_angle_deg: p.raster_angle_deg,
        step: p.step,
        pass_count: p.pass_count,
    }
}

/// The fluting parameters as the operation's spec.
fn spec_flute(p: &FluteParams) -> FluteSpec {
    FluteSpec {
        tool: tool_spec(&p.tool),
        depth: p.depth,
        ramp: match p.ramp {
            FluteRamp::Full => solidcore_toolpath::FluteRamp::Full,
            FluteRamp::Start => solidcore_toolpath::FluteRamp::Start,
            FluteRamp::End => solidcore_toolpath::FluteRamp::End,
            FluteRamp::Both => solidcore_toolpath::FluteRamp::Both,
        },
        ramp_length: p.ramp_length,
        ramp_pct: (p.ramp_by == crate::RampBy::Percent).then_some(p.ramp_pct),
        smooth: p.smooth,
        step: p.step,
    }
}

/// What to say of strokes cut in one pass deeper than the tool's depth per pass: their look comes
/// from that one pass, so they're cut that way, but the bit takes more than it was set for.
fn one_pass_deeper(depth: f64, tool: &Tool) -> Option<String> {
    (depth > tool.pass_depth + 1e-9).then(|| {
        format!(
            "each stroke is cut {} mm deep in one pass, deeper than the {} mm a pass {} is set for: slow the feed, or make the strokes shallower",
            crate::tool::fmt_num(depth),
            crate::tool::fmt_num(tool.pass_depth),
            tool.name()
        )
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
mod relief_tests {
    use super::*;
    use crate::setup::{JobSetup, MachineSetup, ModelPosition, Resolution};

    /// A dome 10 mm high on a 40 × 40 mm slab (a spherical cap of radius 25 over a 20 mm base
    /// radius, its foot at Z 0): the samples a caller reads from such a body, on the grid
    /// [`model_grid`] gives for `kind`.
    pub(super) fn dome(kind: &Kind, setup: &Setup) -> ModelSamples {
        let (min, max) = ([0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
        let grid = model_grid(kind, min, max, setup).unwrap();
        let samples = (0..grid.count())
            .map(|k| {
                let p = grid.point(k);
                let (dx, dy) = (p.x - 20.0, p.y - 20.0);
                let r2 = dx * dx + dy * dy;
                Some(((625.0 - r2).max(0.0).sqrt() - 15.0).max(0.0))
            })
            .collect();
        ModelSamples { grid, min, max, samples, setup: setup.clone(), shape: Vec::new() }
    }

    fn rough() -> Kind {
        let mut p = RoughParams::default();
        p.source.resolution = 0.5;
        Kind::Roughing3d(p)
    }

    fn finish() -> Kind {
        let mut p = FinishParams::default();
        p.source.resolution = 0.5;
        Kind::Finishing3d(p)
    }

    fn zs(ops: &[Op]) -> (f64, f64) {
        let all = ops.iter().flat_map(|o| o.toolpath.passes.iter()).flat_map(|p| p.moves.iter()).filter(|m| !m.rapid).map(|m| m.to.z);
        all.fold((f64::MAX, f64::MIN), |(lo, hi), z| (lo.min(z), hi.max(z)))
    }

    /// Roughing clears down in levels to the slab, leaving its allowance over the dome; finishing
    /// runs its tip over the dome's top and down beside it to the slab.
    #[test]
    fn a_dome_is_roughed_in_levels_and_finished_over_its_top() {
        let setup = Setup::default();
        let kind = rough();
        assert_eq!(needs(&kind), Needs::Model);
        let ops = compute(&kind, "Roughing", &Geometry::Model(&dome(&kind, &setup))).unwrap();
        assert_eq!((ops.len(), ops[0].name.as_str()), (1, "Roughing"));
        let (lo, _) = zs(&ops);
        assert!((-10.0 - 1e-6..=-9.0).contains(&lo), "roughing reaches the slab, 10 mm down, not past it: {lo}");
        // The 9.7 mm to clear (the slab less the allowance) in equal levels of at most the tool's
        // 1 mm pass: ten of 0.97 mm, each cut flat at its level.
        let mut at: std::collections::BTreeMap<i64, usize> = std::collections::BTreeMap::new();
        for m in ops[0].toolpath.passes.iter().flat_map(|p| p.moves.iter()).filter(|m| !m.rapid) {
            *at.entry((m.to.z * 100.0).round() as i64).or_default() += 1;
        }
        let levels: Vec<i64> = at.into_iter().filter(|(_, n)| *n >= 20).map(|(z, _)| z).collect();
        for k in 1..=10 {
            assert!(levels.contains(&(-97 * k)), "a level {:.2} mm down: {levels:?}", 0.97 * k as f64);
        }
        assert_eq!(levels.first(), Some(&-970), "none deeper than 9.7 mm: {levels:?}");

        let kind = finish();
        let ops = compute(&kind, "Finishing", &Geometry::Model(&dome(&kind, &setup))).unwrap();
        let (lo, hi) = zs(&ops);
        assert!(hi.abs() < 0.05, "the tip touches the dome's top, at the material top: {hi}");
        assert!((lo + 10.0).abs() < 0.05, "and comes down beside it to the slab: {lo}");
    }

    /// The setup places the model: with the gap below, a 10 mm model in 18 mm material 2 mm off
    /// the bed sits 6 mm down, and every cut goes 6 mm deeper. No Job Setup leaves it at the top.
    #[test]
    fn the_setup_lowers_the_model_into_the_material() {
        let mut setup = Setup {
            job: Some(JobSetup { thickness: 18.0, ..JobSetup::default() }),
            machine: Some(MachineSetup { model_position: ModelPosition::GapBelow, model_gap: 2.0, ..MachineSetup::default() }),
            ..Setup::default()
        };
        let kind = finish();
        let (lo, hi) = zs(&compute(&kind, "F", &Geometry::Model(&dome(&kind, &setup))).unwrap());
        assert!((hi + 6.0).abs() < 0.05 && (lo + 16.0).abs() < 0.05, "6 mm down: {hi} to {lo}");
        // No room for the gap: refused. None asked for: at the top, and the check against the
        // material says the cut reaches the bed.
        setup.job = Some(JobSetup { thickness: 11.0, ..JobSetup::default() });
        let refused = compute(&kind, "F", &Geometry::Model(&dome(&kind, &setup))).unwrap_err().0;
        assert!(refused.contains("2.00 mm gap below the model doesn't fit"), "{refused}");
        setup.job = Some(JobSetup { thickness: 8.0, ..JobSetup::default() });
        setup.machine = Some(MachineSetup { model_position: ModelPosition::GapBelow, ..MachineSetup::default() });
        let (lo, hi) = zs(&compute(&kind, "F", &Geometry::Model(&dome(&kind, &setup))).unwrap());
        assert!(hi.abs() < 0.05 && (lo + 10.0).abs() < 0.05, "no gap asked for: {hi} to {lo}");
        setup.job = None;
        let (lo, hi) = zs(&compute(&kind, "F", &Geometry::Model(&dome(&kind, &setup))).unwrap());
        assert!(hi.abs() < 0.05 && (lo + 10.0).abs() < 0.05, "no material to place it in: at the top, {hi} to {lo}");
    }

    /// The Job Setup's modelling resolution samples the model more finely when the toolpath
    /// leaves its spacing to it; a toolpath with its own spacing keeps it.
    #[test]
    fn the_job_resolution_sets_the_sampling() {
        // 40 mm across: the tool's 24th sets the standard spacing (0.13 mm) and the very high
        // one's (0.05 mm), within the sample cap.
        let (min, max) = ([0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
        let fine = Setup { job: Some(JobSetup { resolution: Resolution::VeryHigh, ..JobSetup::default() }), ..Setup::default() };
        let automatic = Kind::Roughing3d(RoughParams::default());
        let standard = model_grid(&automatic, min, max, &Setup::default()).unwrap().count();
        assert!(model_grid(&automatic, min, max, &fine).unwrap().count() > 4 * standard, "2.5 times the samples across");
        let own = rough();
        assert_eq!(model_grid(&own, min, max, &Setup::default()).unwrap(), model_grid(&own, min, max, &fine).unwrap());
    }

    /// A 3D toolpath's own numbers are checked before anything is read, with the operation's
    /// messages; a 2D toolpath has no model to read, and one made from an image is not computed
    /// from a body.
    #[test]
    fn a_3d_toolpaths_numbers_are_checked_before_the_model_is_read() {
        let with = |f: &dyn Fn(&mut RoughParams)| {
            let mut p = RoughParams::default();
            f(&mut p);
            check(&Kind::Roughing3d(p)).map_err(|e| e.0)
        };
        assert!(with(&|_| ()).is_ok());
        assert!(with(&|p| p.tool.stepover = 0.0).is_err());
        assert!(with(&|p| p.tool.stepover = 1.5).is_err());
        assert!(with(&|p| p.allowance = -1.0).is_err());
        assert!(with(&|p| p.allowance = f64::NAN).is_err());
        assert!(with(&|p| p.ramp_angle_deg = 95.0).is_err());
        assert!(with(&|p| p.source.scale = 0.0).is_err());
        assert!(check(&Kind::Finishing3d(FinishParams { tolerance: -0.1, ..FinishParams::default() })).is_err());
        let profile = Kind::Profile(Default::default());
        assert!(model_grid(&profile, [0.0; 3], [1.0; 3], &Setup::default()).is_err());
        let imaged = RoughParams { image: Some(Default::default()), ..RoughParams::default() };
        assert_eq!(needs(&Kind::Roughing3d(imaged)), Needs::Image);
        // A body's map that reads nothing: refused, not cut from nothing.
        let kind = rough();
        let mut empty = dome(&kind, &Setup::default());
        empty.samples.iter_mut().for_each(|s| *s = None);
        assert!(compute(&kind, "R", &Geometry::Model(&empty)).is_err());
        // Regions handed to a 3D kind: refused with what it cuts.
        assert!(compute(&kind, "R", &Geometry::Regions(&[])).unwrap_err().0.contains("body"));
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;
    use crate::image::{ImagePlace, ImageRelief, PhotoParams};

    /// 40 × 20 pixels, the left half black and the right half white.
    fn half_black() -> Gray {
        let px = (0..20).flat_map(|_| (0..40).map(|x| if x < 20 { 0 } else { u16::MAX })).collect();
        Gray { w: 40, h: 20, px }
    }

    fn relief() -> ImageRelief {
        ImageRelief { place: ImagePlace { width: 40.0, height: None, x: 0.0, y: 0.0, invert: false }, depth: 3.0 }
    }

    fn zs(ops: &[Op]) -> Vec<[f64; 3]> {
        ops.iter()
            .flat_map(|o| o.toolpath.passes.iter())
            .flat_map(|p| p.moves.iter())
            .filter(|m| !m.rapid)
            .map(|m| [m.to.x, m.to.y, m.to.z])
            .collect()
    }

    /// The picture 40 mm wide is 20 mm tall: finishing rides white at the top (less the top
    /// offset) and black the relief's depth below it; inverted, the halves swap.
    #[test]
    fn an_image_relief_is_white_at_the_top_and_black_its_depth_down() {
        let gray = half_black();
        let setup = Setup::default();
        let finish = |img: ImageRelief, top_offset: f64| {
            let mut p = FinishParams { image: Some(img), ..FinishParams::default() };
            p.source.resolution = 0.25;
            p.source.top_offset = top_offset;
            let kind = Kind::Finishing3d(p);
            check(&kind).unwrap();
            zs(&compute(&kind, "F", &Geometry::Image { gray: &gray, setup: &setup, shape: &[], guide: &[] }).unwrap())
        };
        let at = |pts: &[[f64; 3]], x0: f64, x1: f64| -> Vec<f64> {
            pts.iter().filter(|p| (x0..x1).contains(&p[0]) && (4.0..16.0).contains(&p[1])).map(|p| p[2]).collect()
        };
        let pts = finish(relief(), 0.0);
        assert!(at(&pts, 26.0, 38.0).iter().all(|z| z.abs() < 1e-6));
        assert!(at(&pts, 2.0, 17.0).iter().all(|z| (z + 3.0).abs() < 1e-6));
        let pts = finish(relief(), 1.0);
        assert!(at(&pts, 26.0, 38.0).iter().all(|z| (z + 1.0).abs() < 1e-6), "the top offset lowers white");
        assert!(at(&pts, 2.0, 17.0).iter().all(|z| (z + 4.0).abs() < 1e-6), "and black with it");
        let inverted = ImageRelief { place: ImagePlace { invert: true, ..relief().place }, ..relief() };
        let pts = finish(inverted, 0.0);
        assert!(at(&pts, 26.0, 38.0).iter().all(|z| (z + 3.0).abs() < 1e-6), "inverted: white carves deepest");
    }

    /// Photo V-carve: 20 grooves across 20 mm at 1 mm spacing; with no black depth given, black
    /// carves to where neighbouring grooves meet (spacing / (2 tan 30°) for a 60° bit).
    #[test]
    fn photo_vcarve_carves_black_where_grooves_meet() {
        let gray = half_black();
        let setup = Setup::default();
        let mut p = PhotoParams { place: ImagePlace { width: 40.0, ..ImagePlace::default() }, line_spacing: 1.0, ..PhotoParams::default() };
        p.tool.angle_deg = 60.0;
        let kind = Kind::PhotoVcarve(p);
        check(&kind).unwrap();
        let pts = zs(&compute(&kind, "P", &Geometry::Image { gray: &gray, setup: &setup, shape: &[], guide: &[] }).unwrap());
        // tan 30° = 1 / √3, so the grooves meet √3 / 2 mm down.
        let meet = 3.0_f64.sqrt() / 2.0;
        let lowest = pts.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
        assert!((lowest + meet).abs() < 1e-6, "{lowest} vs {meet}");
        let mut ys: Vec<i64> = pts.iter().filter(|p| p[2] < -0.5).map(|p| (p[1] * 1000.0).round() as i64).collect();
        ys.sort_unstable();
        ys.dedup();
        assert_eq!(ys.len(), 20);
        // White throughout: nothing to carve, said.
        let white = Gray { w: 4, h: 4, px: vec![u16::MAX; 16] };
        assert!(compute(&kind, "P", &Geometry::Image { gray: &white, setup: &setup, shape: &[], guide: &[] }).is_err());
    }

    fn burned(p: LaserPictureParams, gray: &Gray) -> Vec<Op> {
        let geometry = Geometry::Image { gray, setup: &Setup::default(), shape: &[], guide: &[] };
        compute(&Kind::LaserPicture(p), "Photo", &geometry).unwrap()
    }

    /// 40 by 20 mm, its left half black, in 1 mm lines.
    fn laser_photo() -> LaserPictureParams {
        LaserPictureParams { place: ImagePlace { width: 40.0, ..ImagePlace::default() }, line_spacing: 1.0, ..LaserPictureParams::default() }
    }

    /// The black half is burned once, line by line, with this toolpath's power and feed, and the
    /// program says so, whatever the passes the tool cuts with.
    #[test]
    fn a_laser_picture_burns_the_dark_half_line_by_line() {
        let p = LaserPictureParams { power_pct: 40.0, feed: 1500.0, ..laser_photo() };
        assert_eq!(p.tool.passes, 2);
        let ops = burned(p, &half_black());
        assert_eq!(ops[0].toolpath.passes.len(), 20);
        let program = crate::gcode::laser_gcode(&ops, "t", &crate::LaserSetup::default(), &[]).unwrap();
        let from = program.find("G0 X").unwrap();
        let lines: Vec<&str> = program[from..].lines().take(9).collect();
        // Up to 20 mm the picture is black; it blends to white over a pixel there.
        assert_eq!(lines[..2], ["G0 X-2 Y0.5", "G1 X0 Y0.5 S0 F1500"], "{program}");
        assert!(lines[2].ends_with(" S400"), "{lines:?}");
        assert_eq!(program.matches(" F1500").count(), 20, "a feed a line");
        // The window's time, worked out from the lines' ends, is the program's.
        let whole = solidcore_toolpath::estimate(&program, solidcore_toolpath::DwellWord::PSeconds, solidcore_toolpath::RAPID).unwrap();
        let quick = crate::estimate_ops(&ops, &Setup::default()).unwrap();
        assert!(whole.seconds > 10.0 && (whole.seconds - quick.seconds).abs() < 1e-6 * whole.seconds, "{} {}", whole.seconds, quick.seconds);
        assert!(program.contains("1 pass, 40% at 1500 mm/min"), "{program}");
        assert!(!program.contains('Z') || program.lines().filter(|l| l.contains('Z')).all(|l| l.starts_with('(')));
    }

    /// The picture's S words, in order, do not change with where it is cut from: Z zero on the
    /// bed, side 2, or merged by the shortest travel.
    #[test]
    fn a_laser_pictures_powers_do_not_change_with_its_place() {
        use crate::setup::{JobSetup, JobType, Side, ZZero};
        let words = |job: JobSetup, side: Side, merged: bool| {
            let setup = Setup { job: Some(job), ..Setup::default() };
            let ops: Vec<_> = burned(laser_photo(), &half_black()).into_iter().map(|o| ("Photo".to_string(), o, side)).collect();
            let shortest: Vec<_> = merged.then_some(0..1).into_iter().collect();
            let (files, _) = crate::export::export_merged(ops, &shortest, &setup, crate::export::Split::Job, "job", false).unwrap();
            let program = files.into_iter().map(|f| f.gcode).collect::<String>();
            let mut words: Vec<String> =
                program.lines().filter(|l| l.starts_with("G1")).flat_map(|l| l.split(' ')).filter(|w| w.starts_with('S')).map(String::from).collect();
            words.sort();
            words
        };
        let job = JobSetup { width: 100.0, height: 100.0, thickness: 18.0, ..JobSetup::default() };
        let plain = words(job, Side::One, false);
        assert!(plain.iter().any(|w| w == "S1000") && plain.iter().any(|w| w == "S0"), "{plain:?}");
        assert_eq!(words(JobSetup { z_zero: ZZero::Bed, ..job }, Side::One, false), plain);
        assert_eq!(words(JobSetup { job_type: JobType::DoubleSided, ..job }, Side::Two, false), plain);
        assert_eq!(words(job, Side::One, true), plain);
    }

    /// Shades burned with M3, and an overscan off the sheet's edge, are worth knowing; dots with M3
    /// inside the sheet are not.
    #[test]
    fn a_laser_picture_says_what_the_machine_needs() {
        // A mid gray: half_black has no shades between.
        let gray = Gray { w: 1, h: 1, px: vec![u16::MAX / 2] };
        let mut place = laser_photo();
        place.place.width = 20.0;
        let notes = |shading, dynamic_power: bool, x: f64| {
            let mut p = LaserPictureParams { shading, ..place.clone() };
            p.place.x = x;
            let setup = Setup {
                job: Some(crate::JobSetup { width: 100.0, height: 100.0, thickness: 18.0, ..Default::default() }),
                laser: Some(crate::LaserSetup { dynamic_power, ..Default::default() }),
                ..Setup::default()
            };
            crate::checks::check_lasers(&burned(p, &gray), &setup).into_iter().map(|c| c.text).collect::<Vec<_>>()
        };
        assert!(notes(PictureShading::Grayscale, true, 20.0).is_empty());
        assert!(notes(PictureShading::Dots, false, 20.0).is_empty());
        assert!(notes(PictureShading::Grayscale, false, 20.0)[0].contains("M3"));
        assert!(notes(PictureShading::Grayscale, true, 0.0)[0].contains("2 mm past the edge"));
    }

    #[test]
    fn a_laser_pictures_numbers_are_checked() {
        let why = |f: &dyn Fn(&mut LaserPictureParams)| {
            let mut p = LaserPictureParams::default();
            f(&mut p);
            check(&Kind::LaserPicture(p)).map_err(|e| e.0)
        };
        assert!(why(&|_| ()).is_ok());
        assert!(why(&|p| p.tool.kind = ToolKind::VBit).unwrap_err().contains("must be a laser"));
        assert!(why(&|p| p.line_spacing = 0.01).unwrap_err().contains("0.02"));
        assert!(why(&|p| p.power_pct = 101.0).unwrap_err().contains("power"));
        assert!(why(&|p| p.feed = -1.0).unwrap_err().contains("feed"));
        assert!(why(&|p| p.overscan = 101.0).unwrap_err().contains("overscan"));
        assert!(why(&|p| p.place.width = f64::NAN).is_err());
        let low = |shading| {
            move |p: &mut LaserPictureParams| {
                (p.power_pct, p.min_power_pct, p.shading) = (30.0, 40.0, shading);
            }
        };
        assert!(why(&low(PictureShading::Grayscale)).unwrap_err().contains("lowest power is 40"));
        // Dots don't read it.
        assert!(why(&low(PictureShading::Dots)).is_ok());
    }

    /// The numbers are checked before the picture is read, with the operations' messages; a
    /// picture handed to a body's toolpath, or a body to a picture's, is refused with what it
    /// cuts.
    #[test]
    fn an_image_toolpaths_numbers_are_checked_before_the_picture_is_read() {
        let rough = |f: &dyn Fn(&mut ImageRelief)| {
            let mut img = relief();
            f(&mut img);
            check(&Kind::Roughing3d(RoughParams { image: Some(img), ..RoughParams::default() })).map_err(|e| e.0)
        };
        assert!(rough(&|_| ()).is_ok());
        assert_eq!(rough(&|i| i.place.width = 0.0).unwrap_err(), "image width must be above 0");
        assert!(rough(&|i| i.place.x = f64::NAN).is_err());
        assert_eq!(rough(&|i| i.depth = 0.0).unwrap_err(), "relief depth must be above 0");
        assert!(rough(&|i| i.depth = 1e9).unwrap_err().contains("passes"), "levels bounded");
        let photo = |f: &dyn Fn(&mut PhotoParams)| {
            let mut p = PhotoParams::default();
            f(&mut p);
            check(&Kind::PhotoVcarve(p)).map_err(|e| e.0)
        };
        assert!(photo(&|_| ()).is_ok());
        assert_eq!(photo(&|p| p.line_spacing = 0.0).unwrap_err(), "line spacing must be above 0");
        assert_eq!(
            photo(&|p| {
                p.max_depth = 1.0;
                p.min_depth = 2.0
            })
            .unwrap_err(),
            "min_depth must be between 0 and the black depth"
        );
        assert!(photo(&|p| p.lift_length = f64::INFINITY).is_err());
        let imaged = Kind::Finishing3d(FinishParams { image: Some(relief()), ..FinishParams::default() });
        let samples = ModelSamples {
            grid: model_grid(&Kind::Finishing3d(FinishParams::default()), [0.0; 3], [1.0; 3], &Setup::default()).unwrap(),
            min: [0.0; 3],
            max: [1.0; 3],
            samples: vec![],
            setup: Setup::default(),
            shape: Vec::new(),
        };
        assert!(compute(&imaged, "F", &Geometry::Model(&samples)).unwrap_err().0.contains("canvas's picture"));
        let gray = half_black();
        let setup = Setup::default();
        let bodied = Kind::Finishing3d(FinishParams::default());
        assert!(
            compute(&bodied, "F", &Geometry::Image { gray: &gray, setup: &setup, shape: &[], guide: &[] }).unwrap_err().0.contains("cuts a body")
        );
    }

    fn plate() -> Vec<Region> {
        vec![rectangle(0.0, 0.0, 60.0, 40.0)]
    }

    fn deepest(ops: &[Op]) -> f64 {
        ops.iter().map(|o| o.toolpath.deepest()).fold(0.0, f64::max)
    }

    /// Every 2D kind starts as far down as it is told, and goes as much deeper at its bottom.
    #[test]
    fn a_start_depth_lowers_the_whole_cut() {
        let regions = plate();
        let circles = [(Vec2::new(10.0, 10.0), 5.0)];
        let lines = [Path { points: vec![Vec2::new(0.0, 0.0), Vec2::new(30.0, 5.0)], closed: false }];
        let v = Tool { kind: ToolKind::VBit, angle_deg: 60.0, ..Tool::default() };
        let outlines = Geometry::Outlines { regions: &regions, lines: &[], starts: &[], tabs: &[] };
        let areas = Geometry::Regions(&regions);
        let holes = Geometry::Circles(&circles);
        let drawn = Geometry::Lines { paths: &lines, regions: &[] };
        let d = 1.5;
        let pairs: Vec<(Kind, Kind, &Geometry)> = vec![
            (Kind::Profile(ProfileParams::default()), Kind::Profile(ProfileParams { start_depth: d, ..ProfileParams::default() }), &outlines),
            (Kind::Pocket(PocketParams::default()), Kind::Pocket(PocketParams { start_depth: d, ..PocketParams::default() }), &areas),
            (Kind::Drill(DrillParams::default()), Kind::Drill(DrillParams { start_depth: d, ..DrillParams::default() }), &holes),
            (
                Kind::Chamfer(ChamferParams { tool: v.clone(), ..ChamferParams::default() }),
                Kind::Chamfer(ChamferParams { tool: v.clone(), start_depth: d, ..ChamferParams::default() }),
                &areas,
            ),
            (Kind::Fluting(FluteParams::default()), Kind::Fluting(FluteParams { start_depth: d, ..FluteParams::default() }), &drawn),
            (
                Kind::Vcarve { params: VCarveParams::default(), v_tool: v.clone(), clear_tool: None },
                Kind::Vcarve { params: VCarveParams { start_depth: d, ..VCarveParams::default() }, v_tool: v.clone(), clear_tool: None },
                &outlines,
            ),
        ];
        for (at_top, lower, geometry) in pairs {
            let was = deepest(&compute(&at_top, "T", geometry).unwrap());
            let now = deepest(&compute(&lower, "T", geometry).unwrap());
            assert!((now - was - d).abs() < 1e-9, "{}: {was} to {now}", at_top.label());
        }
        for bad in [-1.0, f64::NAN, f64::INFINITY] {
            assert!(check(&Kind::Pocket(PocketParams { start_depth: bad, ..PocketParams::default() })).is_err(), "{bad}");
        }
    }

    #[test]
    fn each_tool_s_cut_is_its_own_operation() {
        let mut region = plate();
        // A 4 mm channel off the plate, which only the smaller tools enter.
        region[0].outer = [[0.0, 0.0], [60.0, 0.0], [60.0, 18.0], [80.0, 18.0], [80.0, 22.0], [60.0, 22.0], [60.0, 40.0], [0.0, 40.0]]
            .iter()
            .map(|&[x, y]| Vec2::new(x, y))
            .collect();
        let tool = |d: f64| Tool { diameter: d, pass_depth: 2.0, ..Tool::default() };
        let p = PocketParams { tool: tool(8.0), more_tools: vec![tool(3.0)], ..PocketParams::default() };
        let ops = compute(&Kind::Pocket(p.clone()), "Tray", &Geometry::Regions(&region)).unwrap();
        let names: Vec<(&str, f64)> = ops.iter().map(|o| (o.name.as_str(), o.tool.diameter)).collect();
        assert_eq!(names, [("Tray (clearing)", 8.0), ("Tray", 3.0)]);
        // A tool with nothing left to do makes no operation, and the toolpath says so.
        let ops = compute(&Kind::Pocket(PocketParams { more_tools: vec![tool(8.0)], ..p.clone() }), "Tray", &Geometry::Regions(&plate())).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].name, "Tray");
        assert!(!ops[0].toolpath.notes.is_empty());
        // A V-carve with two clearing tools: both, then the V-bit.
        let v = Tool { kind: ToolKind::VBit, angle_deg: 60.0, diameter: 12.0, ..Tool::default() };
        let params = VCarveParams { max_depth: 1.0, more_clear_tools: vec![tool(2.0)], ..VCarveParams::default() };
        let kind = Kind::Vcarve { params: params.clone(), v_tool: v.clone(), clear_tool: Some(tool(8.0)) };
        let ops = compute(&kind, "Sign", &Geometry::Regions(&region)).unwrap();
        let names: Vec<&str> = ops.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["Sign (clearing 1)", "Sign (clearing 2)", "Sign"]);
        // A 3D finish's bigger tools finish too, and are named for it; one that cuts nothing makes none.
        let cut =
            || Toolpath { passes: vec![Pass { moves: vec![crate::Move { to: Vec3::new(1.0, 1.0, -1.0), rapid: false }] }], ..Toolpath::default() };
        let tools = [tool(8.0), tool(6.0), tool(3.0), tool(1.0)];
        let refs: Vec<&Tool> = tools.iter().collect();
        let ops = tool_ops(vec![cut(), Toolpath::default(), cut(), cut()], &refs, "Relief", "finishing");
        let names: Vec<(&str, f64)> = ops.iter().map(|o| (o.name.as_str(), o.tool.diameter)).collect();
        assert_eq!(names, [("Relief (finishing 1)", 8.0), ("Relief (finishing 2)", 3.0), ("Relief", 1.0)]);
        assert!(check(&Kind::Vcarve { params, v_tool: v, clear_tool: None }).is_err(), "a second clearing tool with no first");
        assert!(check(&Kind::Pocket(PocketParams { more_tools: vec![tool(1.0); MAX_MORE_TOOLS + 1], ..p })).is_err());
    }

    /// The tool's centre stays where the boundary lets it, for each boundary.
    #[test]
    fn a_boundary_keeps_the_tool_where_it_says() {
        let job = crate::JobSetup { width: 100.0, height: 80.0, x: -20.0, y: -10.0, fit_to_part: Some(false), ..Default::default() };
        let setup = Setup { job: Some(job), ..Default::default() };
        let reach = |kind: &Kind, shape: &[Region]| {
            let mut m = super::relief_tests::dome(kind, &setup);
            m.shape = shape.to_vec();
            let ops = compute(kind, "F", &Geometry::Model(&m)).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            let all = ops.iter().flat_map(|o| o.toolpath.passes.iter().flat_map(|p| p.points()));
            all.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, q| [b[0].min(q.x), b[1].min(q.y), b[2].max(q.x), b[3].max(q.y)])
        };
        let near = |a: [f64; 4], b: [f64; 4], tol: f64| a.iter().zip(b).all(|(a, b)| (a - b).abs() < tol);
        let shape = [rectangle(10.0, 12.0, 30.0, 28.0)];
        let tool = Tool { diameter: 4.0, pass_depth: 1.0, stepover: 0.4, ..Tool::default() };
        for (boundary, offset, want) in [
            (Boundary::Material, 0.0, [-20.0, -10.0, 80.0, 70.0]),
            (Boundary::Shape, 0.0, [10.0, 12.0, 30.0, 28.0]),
            (Boundary::Shape, 1.5, [8.5, 10.5, 31.5, 29.5]),
            (Boundary::Shape, -2.0, [12.0, 14.0, 28.0, 26.0]),
            (Boundary::Model, 0.0, [0.0, 0.0, 40.0, 40.0]),
        ] {
            let finish = Kind::Finishing3d(FinishParams { tool: tool.clone(), boundary, boundary_offset: offset, ..FinishParams::default() });
            let got = reach(&finish, &shape);
            assert!(near(got, want, 0.8), "finishing {boundary:?} {offset}: {got:?}");
            // Over the smallest area the dome lies too near the top for a 1 mm step.
            let fine = Tool { pass_depth: if offset < 0.0 { 0.3 } else { 1.0 }, ..tool.clone() };
            let rough = Kind::Roughing3d(RoughParams { tool: fine, boundary, boundary_offset: offset, ..RoughParams::default() });
            let got = reach(&rough, &shape);
            let inside = got[0] > want[0] - 0.8 && got[1] > want[1] - 0.8 && got[2] < want[2] + 0.8 && got[3] < want[3] + 0.8;
            assert!(inside, "roughing {boundary:?} {offset}: {got:?}");
        }
        let finish = Kind::Finishing3d(FinishParams { tool, boundary: Boundary::Shape, ..FinishParams::default() });
        let m = super::relief_tests::dome(&finish, &setup);
        assert!(compute(&finish, "F", &Geometry::Model(&m)).unwrap_err().0.contains("none is picked"));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::float_cmp)]
mod laser_tests {
    use super::*;
    use cad_geom::ring::Ring;

    /// The 20 mm square the laser tests cut.
    fn region() -> Region {
        Region { outer: Ring::new(vec![Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]), holes: vec![] }
    }

    fn compute_laser(p: LaserParams) -> Vec<Op> {
        compute(&Kind::LaserProfile(p), "L", &Geometry::Regions(&[region()])).unwrap()
    }

    /// The toolpath's own power and feed ride on its operation's tool for this run; 0 leaves the
    /// tool's own, as always.
    #[test]
    fn a_toolpath_carries_its_own_power_and_feed() {
        let tool = crate::laser::laser_tool();
        let ops = compute_laser(LaserParams { tool: tool.clone(), ..Default::default() });
        assert_eq!((ops[0].tool.power_pct, ops[0].tool.feed), (tool.power_pct, tool.feed));
        let ops = compute_laser(LaserParams { tool: tool.clone(), power_pct: 40.0, feed: 150.0, ..Default::default() });
        assert_eq!((ops[0].tool.power_pct, ops[0].tool.feed), (40.0, 150.0));
    }

    /// A lead comes on and off the cut from the waste beside it, and an overcut runs on past the
    /// start: both reach the toolpath, on the line and without a warning.
    #[test]
    fn a_lead_and_an_overcut_reach_the_toolpath() {
        // One pass, so the lengths read as one round of the square.
        let tool = Tool { passes: 1, ..crate::laser::laser_tool() };
        let length = |ops: &[Op]| ops[0].toolpath.cut_length();
        let plain = compute_laser(LaserParams { tool: tool.clone(), side: Side::On, ..Default::default() });
        let led = compute_laser(LaserParams {
            tool: tool.clone(),
            side: Side::On,
            lead: Lead::Straight,
            lead_length: 5.0,
            lead_out: true,
            ..Default::default()
        });
        assert!(led[0].toolpath.warnings.is_empty(), "{:?}", led[0].toolpath.warnings);
        assert!(length(&led) > length(&plain), "{} > {}", length(&led), length(&plain));
        let over = compute_laser(LaserParams { tool, side: Side::On, overcut: 5.0, ..Default::default() });
        assert!(over[0].toolpath.warnings.is_empty(), "{:?}", over[0].toolpath.warnings);
        let more = length(&over) - length(&plain);
        assert!((more - 5.0).abs() < 1e-6, "{more}");
    }

    /// The bounds on the new settings, in the operation's own words.
    #[test]
    fn a_bad_lead_overcut_or_override_is_refused() {
        let tool = crate::laser::laser_tool();
        let kind = |p: LaserParams| Kind::LaserProfile(LaserParams { tool: tool.clone(), ..p });
        let ok = |p: LaserParams| {
            let d = format!("{p:?}");
            assert!(check(&kind(p)).is_ok(), "{d}");
        };
        let bad = |p: LaserParams| {
            let d = format!("{p:?}");
            assert!(check(&kind(p)).is_err(), "{d}");
        };
        ok(LaserParams::default());
        ok(LaserParams { power_pct: 40.0, feed: 150.0, ..Default::default() });
        ok(LaserParams { lead: Lead::Straight, ..Default::default() });
        ok(LaserParams { lead: Lead::Arc, ..Default::default() });
        bad(LaserParams { power_pct: 101.0, ..Default::default() });
        bad(LaserParams { power_pct: -1.0, ..Default::default() });
        bad(LaserParams { power_pct: f64::NAN, ..Default::default() });
        bad(LaserParams { feed: -1.0, ..Default::default() });
        bad(LaserParams { feed: f64::NAN, ..Default::default() });
        bad(LaserParams { lead: Lead::Straight, lead_angle_deg: 95.0, ..Default::default() });
        bad(LaserParams { lead: Lead::Straight, lead_length: 0.0, ..Default::default() });
        bad(LaserParams { lead: Lead::Arc, lead_radius: 0.0, ..Default::default() });
        bad(LaserParams { overcut: -1.0, ..Default::default() });
        bad(LaserParams { overcut: f64::NAN, ..Default::default() });
    }
}

/// Setups that can't cut what was asked say so.
#[cfg(test)]
mod setup_tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use crate::ops::PassesBy;

    fn square(x: f64, side: f64) -> Region {
        rectangle(x, 0.0, x + side, side)
    }

    fn said(kind: &Kind, regions: &[Region]) -> Vec<String> {
        compute(kind, "Cut", &Geometry::Regions(regions)).unwrap().into_iter().flat_map(|o| o.toolpath.warnings).collect()
    }

    #[test]
    fn shapes_closer_than_the_cut_are_said() {
        let profile = |diameter: f64, side: Side| {
            let tool = Tool { diameter, ..Tool::default() };
            Kind::Profile(ProfileParams { tool, side, depth: 3.0, ..ProfileParams::default() })
        };
        let row = [square(0.0, 20.0), square(24.0, 20.0)];
        let warned = said(&profile(6.0, Side::Outside), &row);
        assert!(warned.len() == 1 && warned[0].contains("4.00 mm apart") && warned[0].contains("takes 6.00 mm"), "{warned:?}");
        assert_eq!(said(&profile(4.0, Side::Outside), &row), Vec::<String>::new(), "a tool as wide as the gap");
        assert_eq!(said(&profile(6.0, Side::Inside), &row), Vec::<String>::new());
        assert_eq!(said(&profile(6.0, Side::Outside), &row[..1]), Vec::<String>::new());
    }

    /// A 20 mm square and a 90 degree bit held to 3 mm: it reaches 3 mm from each edge and leaves
    /// the middle. A clearing tool takes it, and a bit let down 10 mm reaches it all.
    #[test]
    fn a_v_carve_wider_than_the_bit_reaches_is_said() {
        let carve = |max_depth: f64, clear: bool, tip: f64| Kind::Vcarve {
            params: VCarveParams { max_depth, ..VCarveParams::default() },
            v_tool: Tool { kind: ToolKind::VBit, diameter: 30.0, angle_deg: 90.0, tip_diameter: tip, ..Tool::default() },
            clear_tool: clear.then(|| Tool { diameter: 3.0, ..Tool::default() }),
        };
        let shape = [square(0.0, 20.0)];
        let warned = said(&carve(3.0, false, 0.0), &shape);
        assert!(warned.len() == 1 && warned[0].contains("maximum depth of 3 mm"), "{warned:?}");
        assert_eq!(said(&carve(3.0, true, 0.0), &shape), Vec::<String>::new());
        assert_eq!(said(&carve(11.0, false, 0.0), &shape), Vec::<String>::new());
        // The same cut with a flat tip: the passes are the pointed bit's, so it cuts wider.
        let ops = |tip| compute(&carve(11.0, false, tip), "Cut", &Geometry::Regions(&shape)).unwrap();
        assert_eq!(ops(0.5)[0].toolpath.passes, ops(0.0)[0].toolpath.passes);
        assert_eq!(said(&carve(11.0, false, 0.5), &shape), Vec::<String>::new());
        let flat = ops(0.5);
        assert!(flat[0].toolpath.notes.iter().any(|n| n.contains("0.5 mm wider")), "{:?}", flat[0].toolpath.notes);
    }

    /// The settings an inlay opens with clear the plug's background with the starter 1/4 in end
    /// mill, whichever starter V-bit carves it. In a margin too narrow for the end mill the
    /// background stays, and that is said.
    #[test]
    fn an_inlay_as_it_opens_clears_its_plugs_background() {
        let plug = |angle_deg: f64, margin: f64| Kind::Inlay {
            inlay: InlayParams { margin, ..InlayParams::default() },
            params: VCarveParams::default(),
            v_tool: Tool { kind: ToolKind::VBit, diameter: 12.7, angle_deg, ..Tool::default() },
            clear_tool: Some(Tool { diameter: 6.35, ..Tool::default() }),
            part: InlayPart::Male,
        };
        let shape = [square(0.0, 40.0)];
        let ops = |angle, margin| compute(&plug(angle, margin), "Cut", &Geometry::Regions(&shape)).unwrap();
        for angle in [60.0, 90.0] {
            let cut = ops(angle, InlayParams::default().margin);
            assert_eq!(cut.len(), 2, "{angle}: the clearing, then the V-bit");
            assert!(cut.iter().all(|o| o.toolpath.warnings.is_empty()));
            let floor = cut[0].toolpath.passes.iter().flat_map(|p| &p.moves).map(|m| m.to.z).fold(0.0, f64::min);
            assert!((floor + 7.5).abs() < 1e-9, "2.5 mm down and 5 mm more: {floor}");
            let narrow = ops(angle, 5.0);
            assert_eq!(narrow.len(), 1);
            assert!(narrow[0].toolpath.warnings[0].contains("does not fit"), "{:?}", narrow[0].toolpath.warnings);
        }
    }

    /// A texture: one operation of scoops, the start depth lowering it all; a flat end mill and a
    /// spread past 1 refused.
    #[test]
    fn a_texture_scoops_inside_its_shape() {
        let shape = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let kind = |p: TextureParams| Kind::Texture(p);
        let ops = compute(&kind(TextureParams::default()), "Panel", &Geometry::Regions(&shape)).unwrap();
        assert_eq!(ops.len(), 1);
        let deepest = |ops: &[Op]| ops[0].toolpath.passes.iter().flat_map(|p| &p.moves).map(|m| m.to.z).fold(0.0, f64::min);
        assert!(deepest(&ops) >= -1.5 - 1e-9 && deepest(&ops) < -1.0, "{}", deepest(&ops));
        let lowered = compute(&kind(TextureParams { start_depth: 1.0, ..TextureParams::default() }), "Panel", &Geometry::Regions(&shape)).unwrap();
        assert!((deepest(&lowered) - deepest(&ops) + 1.0).abs() < 1e-9);
        let refused = |p: TextureParams, says: &str| {
            let e = check(&kind(p)).unwrap_err();
            assert!(e.0.contains(says), "{}", e.0);
        };
        refused(TextureParams { tool: Tool { diameter: 6.0, ..Tool::default() }, ..TextureParams::default() }, "round-nosed");
        refused(TextureParams { spread: 1.5, ..TextureParams::default() }, "spread");
        // Deeper than the tool's depth per pass: still one pass, and said.
        let said = |p: TextureParams| compute(&kind(p), "Panel", &Geometry::Regions(&shape)).unwrap()[0].toolpath.warnings.clone();
        assert!(!said(TextureParams::default()).iter().any(|w| w.contains("in one pass")));
        let shallow_passes = TextureParams { tool: Tool { pass_depth: 1.0, ..TextureParams::default().tool }, ..TextureParams::default() };
        assert!(said(shallow_passes).iter().any(|w| w.contains("1.5 mm deep in one pass")));
    }

    /// Sketch carving: one operation of strokes along the line, none deeper than the depth, the
    /// start depth lowering it all; a flat end mill and spacing past the length refused.
    #[test]
    fn sketch_carving_strokes_along_its_lines() {
        let line = [Path { points: vec![Vec2::new(0.0, 0.0), Vec2::new(50.0, 0.0)], closed: false }];
        let kind = |p: SketchParams| Kind::SketchCarve(p);
        let geometry = Geometry::Lines { paths: &line, regions: &[] };
        let ops = compute(&kind(SketchParams::default()), "Sketch", &geometry).unwrap();
        assert_eq!(ops.len(), 1);
        let deepest = |ops: &[Op]| ops[0].toolpath.passes.iter().flat_map(|p| &p.moves).map(|m| m.to.z).fold(0.0, f64::min);
        assert!(deepest(&ops) >= -0.8 - 1e-9 && deepest(&ops) < -0.4, "{}", deepest(&ops));
        let lowered = compute(&kind(SketchParams { start_depth: 1.0, ..SketchParams::default() }), "Sketch", &geometry).unwrap();
        assert!((deepest(&lowered) - deepest(&ops) + 1.0).abs() < 1e-9);
        let hatched = compute(&kind(SketchParams { hatch: SketchHatch::Across, ..SketchParams::default() }), "Sketch", &geometry).unwrap();
        assert!(hatched[0].toolpath.passes.len() > ops[0].toolpath.passes.len());
        let refused = |p: SketchParams, says: &str| {
            let e = check(&kind(p)).unwrap_err();
            assert!(e.0.contains(says), "{}", e.0);
        };
        refused(SketchParams { tool: Tool { diameter: 6.0, ..Tool::default() }, ..SketchParams::default() }, "V-bit");
        refused(SketchParams { spacing: 20.0, ..SketchParams::default() }, "dashes");
        refused(SketchParams { hatch: SketchHatch::Across, hatch_angle_deg: 0.0, ..SketchParams::default() }, "hatching");
        // Deeper than the tool's depth per pass: still one pass, and said.
        let deep = SketchParams { tool: Tool { pass_depth: 0.5, ..SketchParams::default().tool }, ..SketchParams::default() };
        let ops = compute(&kind(deep), "Sketch", &geometry).unwrap();
        assert!(ops[0].toolpath.warnings.iter().any(|w| w.contains("0.8 mm deep in one pass")), "{:?}", ops[0].toolpath.warnings);
    }

    /// A drag knife: a closed square cut from the middle of its first side with the spindle off, on
    /// past its start; a tool that isn't a drag knife and an overcut shorter than the offset refused.
    #[test]
    fn a_drag_knife_cuts_with_the_spindle_off() {
        let square = Path { points: vec![Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)], closed: true };
        let paths = [square];
        let kind = |p: DragKnifeParams| Kind::DragKnife(p);
        let ops = compute(&kind(DragKnifeParams::default()), "Card", &Geometry::Lines { paths: &paths, regions: &[] }).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].tool.rpm, 0.0);
        let first = ops[0].toolpath.passes[0].moves[0].to;
        assert!((first.x - 10.25).abs() < 1e-9 && first.y.abs() < 1e-9 && (first.z + 0.3).abs() < 1e-9, "{first:?}");
        assert!(ops[0].toolpath.notes.iter().any(|n| n.contains("+X")));
        let refused = |p: DragKnifeParams, says: &str| {
            let e = check(&kind(p)).unwrap_err();
            assert!(e.0.contains(says), "{}", e.0);
        };
        refused(DragKnifeParams { tool: Tool { diameter: 6.0, ..Tool::default() }, ..DragKnifeParams::default() }, "drag knife");
        refused(DragKnifeParams { overcut: 0.1, ..DragKnifeParams::default() }, "overcut");
        let mut no_offset = DragKnifeParams::default();
        no_offset.tool.blade_offset = 0.0;
        refused(no_offset, "blade offset");
    }

    /// Keyhole slots: one pass a circle, plunged at its centre, run out and back; the start depth
    /// lowers it all. A tool that isn't a keyhole bit, or a slot shallower than its head, is
    /// refused.
    #[test]
    fn keyhole_slots_plunge_run_and_return() {
        let circles = [(Vec2::new(10.0, 10.0), 2.0), (Vec2::new(40.0, 10.0), 2.0)];
        let kind = |p: KeyholeParams| Kind::KeyholeSlot(p);
        let ops = compute(&kind(KeyholeParams::default()), "Hang", &Geometry::Circles(&circles)).unwrap();
        assert_eq!(ops.len(), 1);
        let passes = &ops[0].toolpath.passes;
        assert_eq!(passes.len(), 2);
        for p in passes {
            let (first, last) = (p.moves[1].to, p.moves.last().unwrap().to);
            assert!((first.x - last.x).abs() < 1e-9 && (first.y - last.y).abs() < 1e-9, "it ends where it plunged");
            let far = p.moves[2].to;
            assert!((far.y - first.y - 12.0).abs() < 1e-9 && (far.z + 8.0).abs() < 1e-9, "{far:?}");
        }
        let lowered = compute(&kind(KeyholeParams { start_depth: 1.0, ..KeyholeParams::default() }), "Hang", &Geometry::Circles(&circles)).unwrap();
        let floor = lowered[0].toolpath.passes.iter().flat_map(|p| &p.moves).map(|m| m.to.z).fold(0.0, f64::min);
        assert!((floor + 9.0).abs() < 1e-9, "{floor}");
        let refused = |p: KeyholeParams, says: &str| {
            let e = check(&kind(p)).unwrap_err();
            assert!(e.0.contains(says), "{}", e.0);
        };
        refused(KeyholeParams { tool: Tool { diameter: 6.0, ..Tool::default() }, ..KeyholeParams::default() }, "keyhole bit");
        refused(KeyholeParams { depth: 2.0, ..KeyholeParams::default() }, "no lip");
        // Exactly as deep as the head is tall leaves no lip either.
        let head = KeyholeParams::default().tool.flute_length;
        refused(KeyholeParams { depth: head, ..KeyholeParams::default() }, "no lip");
        // A slot deeper than the head, as every one is, is no cut too deep for the bit.
        assert!(crate::check_tools(&ops).is_empty(), "{:?}", crate::check_tools(&ops));
        let mut wide_neck = KeyholeParams::default();
        wide_neck.tool.neck_diameter = wide_neck.tool.diameter;
        refused(wide_neck, "neck narrower");
    }

    /// A shape standing in another's hole keeps its plug: the hole's clearing goes round it. An
    /// 80 mm square with a 60 mm hole, and a 20 mm square in the hole.
    #[test]
    fn an_inlay_keeps_the_plug_of_a_shape_in_a_hole() {
        let side = |x: f64, s: f64, clockwise: bool| {
            let mut points = vec![Vec2::new(x, x), Vec2::new(x + s, x), Vec2::new(x + s, x + s), Vec2::new(x, x + s)];
            if clockwise {
                points.reverse();
            }
            cad_geom::ring::Ring::new(points)
        };
        let frame = Region { outer: side(0.0, 80.0, false), holes: vec![side(10.0, 60.0, true)] };
        let island = Region { outer: side(30.0, 20.0, false), holes: Vec::new() };
        let plug = Kind::Inlay {
            inlay: InlayParams::default(),
            params: VCarveParams::default(),
            v_tool: Tool { kind: ToolKind::VBit, diameter: 12.7, angle_deg: 60.0, ..Tool::default() },
            clear_tool: Some(Tool { diameter: 6.0, ..Tool::default() }),
            part: InlayPart::Male,
        };
        let ops = compute(&plug, "Cut", &Geometry::Regions(&[frame, island])).unwrap();
        let moves = ops.iter().flat_map(|o| &o.toolpath.passes).flat_map(|p| &p.moves);
        // Mirrored about x = 40, the island's plug stands at 30..50 both ways; well inside it,
        // nothing cuts below its face.
        let top = -InlayParams::default().start_depth;
        let inside = moves.filter(|m| m.to.z < top - 1e-6 && (33.0..47.0).contains(&m.to.x) && (33.0..47.0).contains(&m.to.y)).count();
        assert_eq!(inside, 0, "the island's plug is left standing");
        assert!(ops.iter().all(|o| o.toolpath.warnings.is_empty()), "{:?}", ops.iter().map(|o| &o.toolpath.warnings).collect::<Vec<_>>());
    }

    /// A plug needs a margin to clear round it: 0 is refused, unless only the pocket is cut or the
    /// background runs to the sheet's edges.
    #[test]
    fn an_inlay_plug_with_no_margin_is_refused() {
        let with = |part, margin: f64, plug_to_edge| Kind::Inlay {
            inlay: InlayParams { margin, plug_to_edge, ..InlayParams::default() },
            params: VCarveParams::default(),
            v_tool: Tool { kind: ToolKind::VBit, diameter: 12.7, angle_deg: 60.0, ..Tool::default() },
            clear_tool: Some(Tool { diameter: 6.0, ..Tool::default() }),
            part,
        };
        for part in [InlayPart::Male, InlayPart::Both] {
            let e = check(&with(part, 0.0, false)).unwrap_err();
            assert!(e.0.contains("margin round the plug is 0"), "{}", e.0);
        }
        assert!(check(&with(InlayPart::Female, 0.0, false)).is_ok());
        assert!(check(&with(InlayPart::Male, 0.0, true)).is_ok());
    }

    /// Run out to the sheet's edges, a shape touching an edge is refused, and one closer to it
    /// than the clearing tool is wide is said.
    #[test]
    fn an_inlay_plug_near_the_sheet_edge_is_refused_or_said() {
        let plug = Kind::Inlay {
            inlay: InlayParams { plug_to_edge: true, ..InlayParams::default() },
            params: VCarveParams::default(),
            v_tool: Tool { kind: ToolKind::VBit, diameter: 12.7, angle_deg: 60.0, ..Tool::default() },
            clear_tool: Some(Tool { diameter: 6.0, ..Tool::default() }),
            part: InlayPart::Male,
        };
        let shape = [square(0.0, 40.0)];
        let on = |x0: f64| Geometry::OnSheet { regions: &shape, sheet: Some((Vec2::new(x0, -20.0), Vec2::new(100.0, 60.0))) };
        let e = compute(&plug, "Cut", &on(0.0)).unwrap_err();
        assert!(e.0.contains("touches an edge"), "{}", e.0);
        let near = compute(&plug, "Cut", &on(-1.0)).unwrap();
        let warned: Vec<&String> = near.iter().flat_map(|o| &o.toolpath.warnings).collect();
        assert!(warned.iter().any(|w| w.contains("1.00 mm from the sheet's edge")), "{warned:?}");
        let clear = compute(&plug, "Cut", &on(-20.0)).unwrap();
        assert!(clear.iter().all(|o| o.toolpath.warnings.is_empty()), "{:?}", clear.iter().map(|o| &o.toolpath.warnings).collect::<Vec<_>>());
    }

    /// The work budget counts each pass once, however the passes are set: 100 passes asked for by
    /// number are 100 times one pass, not 100 times 100.
    #[test]
    fn set_passes_are_counted_once_in_the_budget() {
        let tool = Tool { diameter: 6.0, pass_depth: 0.1, ..Tool::default() };
        let shapes: Vec<Region> = (0..2).map(|k| square(f64::from(k) * 40.0, 20.0)).collect();
        for passes in [PassesBy::Tool, PassesBy::Count] {
            let p = ProfileParams { tool: tool.clone(), depth: 10.0, passes, pass_count: 100, ..ProfileParams::default() };
            let ops = compute(&Kind::Profile(p), "Cut", &Geometry::Regions(&shapes)).unwrap();
            assert_eq!(ops[0].toolpath.passes.len(), 2 * 100, "{passes:?}");
            let p = PocketParams { tool: tool.clone(), depth: 10.0, passes, pass_count: 100, ..PocketParams::default() };
            assert!(compute(&Kind::Pocket(p), "Cut", &Geometry::Regions(&shapes)).is_ok(), "{passes:?}");
        }
    }

    fn straight_inlay(part: InlayPart, inlay: StraightInlayParams) -> Kind {
        let tool = Tool { diameter: 6.0, pass_depth: 3.0, ..Tool::default() };
        Kind::StraightInlay { inlay, pocket: PocketParams { tool, depth: 3.0, ..PocketParams::default() }, part }
    }

    /// The x the cut's moves span, and its deepest z.
    fn reach(op: &Op) -> (f64, f64, f64) {
        let moves = op.toolpath.passes.iter().flat_map(|p| &p.moves);
        moves.fold((f64::INFINITY, f64::NEG_INFINITY, 0.0), |(lo, hi, z), m| (lo.min(m.to.x), hi.max(m.to.x), f64::min(z, m.to.z)))
    }

    /// Both parts: the pocket, then the plug beside it, the plug's background cleared as deep as
    /// the plug is tall. Each part alone is cut where it is drawn.
    #[test]
    fn a_straight_inlay_cuts_its_pocket_then_its_plug_beside_it() {
        let shape = [square(0.0, 40.0)];
        let ops = compute(&straight_inlay(InlayPart::Both, StraightInlayParams::default()), "Star", &Geometry::Regions(&shape)).unwrap();
        assert_eq!(ops.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Star - pocket", "Star - plug"]);
        assert!(ops.iter().all(|o| o.toolpath.warnings.is_empty()), "{:?}", ops.iter().map(|o| &o.toolpath.warnings).collect::<Vec<_>>());
        let (lo, hi, floor) = reach(&ops[0]);
        assert!(lo > 0.0 && hi < 40.0 && (floor + 3.0).abs() < 1e-9, "the pocket: {lo} {hi} {floor}");
        let (lo, _, floor) = reach(&ops[1]);
        assert!(lo > 40.0, "the plug is cut beside the pocket: {lo}");
        assert!((floor + 4.0).abs() < 1e-9, "the plug stands 4 mm: {floor}");
        let alone = |part| compute(&straight_inlay(part, StraightInlayParams::default()), "Star", &Geometry::Regions(&shape)).unwrap();
        let female = alone(InlayPart::Female);
        assert_eq!(female.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Star - pocket"]);
        let male = alone(InlayPart::Male);
        assert_eq!(male.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Star - plug"]);
        let (lo, hi, _) = reach(&male[0]);
        assert!(lo < 0.0 && hi > 40.0 && hi < 60.0, "the plug alone, where it is drawn, its margin round it: {lo} {hi}");
        // The names follow a rename, part and all.
        let renamed = renamed(&straight_inlay(InlayPart::Both, StraightInlayParams::default()), &ops, "Moon");
        assert_eq!(renamed.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Moon - pocket", "Moon - plug"]);
    }

    /// Plug pieces closer than the tool is wide can't be cleared between: the plug can't seat, and
    /// the toolpath says so.
    #[test]
    fn a_straight_inlay_says_when_its_plug_pieces_are_too_close() {
        let shapes = [square(0.0, 20.0), square(24.0, 20.0)];
        let ops = compute(&straight_inlay(InlayPart::Male, StraightInlayParams::default()), "Cut", &Geometry::Regions(&shapes)).unwrap();
        let warned = &ops.last().unwrap().toolpath.warnings;
        assert!(warned.len() == 1 && warned[0].contains("4.20 mm apart") && warned[0].contains("6.00 mm tool"), "{warned:?}");
        let apart = [square(0.0, 20.0), square(30.0, 20.0)];
        let ops = compute(&straight_inlay(InlayPart::Male, StraightInlayParams::default()), "Cut", &Geometry::Regions(&apart)).unwrap();
        assert!(ops.iter().all(|o| o.toolpath.warnings.is_empty()));
    }

    #[test]
    fn a_straight_inlay_refuses_what_would_spoil_the_fit() {
        let fine = straight_inlay(InlayPart::Both, StraightInlayParams::default());
        assert!(check(&fine).is_ok());
        let with = |f: &dyn Fn(&mut StraightInlayParams, &mut PocketParams, &mut InlayPart)| {
            let mut kind = fine.clone();
            let Kind::StraightInlay { inlay, pocket, part } = &mut kind else { panic!("a straight inlay") };
            f(inlay, pocket, part);
            check(&kind).map_err(|e| e.0)
        };
        let refused = |f: &dyn Fn(&mut StraightInlayParams, &mut PocketParams, &mut InlayPart), says: &str| {
            let e = with(f).unwrap_err();
            assert!(e.contains(says), "{e}");
        };
        refused(&|_, p, _| p.allowance = 0.2, "allowance");
        refused(&|i, _, _| i.plug_height = 2.0, "at least as tall");
        refused(&|i, _, _| i.clearance = -0.1, "`clearance`");
        refused(&|i, _, _| i.margin = f64::NAN, "`margin`");
        refused(
            &|i, _, part| {
                i.plug_to_edge = true;
                *part = InlayPart::Both
            },
            "own sheet",
        );
        refused(&|_, p, _| p.tool.kind = ToolKind::BullNose, "flat end mills");
        refused(&|_, p, _| p.more_tools = vec![Tool { kind: ToolKind::BallNose, diameter: 3.0, ..Tool::default() }], "flat end mills");
        // The plug's background is a pocket too, and its passes are bounded as a pocket's are.
        refused(
            &|i, p, _| {
                p.tool.pass_depth = 0.001;
                i.plug_height = 10.0
            },
            "passes",
        );
        assert!(
            with(&|i, _, part| {
                i.plug_to_edge = true;
                *part = InlayPart::Male
            })
            .is_ok()
        );
        // Run out to the edges, the plug needs a sheet to run out to.
        let mut kind = fine.clone();
        if let Kind::StraightInlay { inlay, part, .. } = &mut kind {
            inlay.plug_to_edge = true;
            *part = InlayPart::Male;
        }
        let shape = [square(0.0, 40.0)];
        let e = compute(&kind, "Cut", &Geometry::Regions(&shape)).unwrap_err();
        assert!(e.0.contains("no size of its own"), "{}", e.0);
    }

    fn ring(x: f64, y: f64, side: f64, clockwise: bool) -> cad_geom::ring::Ring<Vec2> {
        let mut points = vec![Vec2::new(x, y), Vec2::new(x + side, y), Vec2::new(x + side, y + side), Vec2::new(x, y + side)];
        if clockwise {
            points.reverse();
        }
        cad_geom::ring::Ring::new(points)
    }

    /// A shape standing in another's hole keeps its plug: no cutting move goes inside it.
    #[test]
    fn a_straight_inlay_keeps_the_plug_of_a_shape_in_a_hole() {
        let frame = Region { outer: ring(0.0, 0.0, 80.0, false), holes: vec![ring(10.0, 10.0, 60.0, true)] };
        let island = Region { outer: ring(30.0, 30.0, 20.0, false), holes: Vec::new() };
        let ops = compute(&straight_inlay(InlayPart::Male, StraightInlayParams::default()), "Cut", &Geometry::Regions(&[frame, island])).unwrap();
        let moves = ops.iter().flat_map(|o| &o.toolpath.passes).flat_map(|p| &p.moves);
        let inside = moves.filter(|m| m.to.z < -1e-9 && (32.0..48.0).contains(&m.to.x) && (32.0..48.0).contains(&m.to.y)).count();
        assert_eq!(inside, 0, "the island's plug is left standing");
    }

    /// The tool must go round the plug: a margin no wider than it is refused, unless only the
    /// pocket is cut.
    #[test]
    fn a_straight_inlay_refuses_a_margin_the_tool_cannot_go_round() {
        for margin in [0.0, 4.0, 6.0] {
            let e = check(&straight_inlay(InlayPart::Male, StraightInlayParams { margin, ..StraightInlayParams::default() })).unwrap_err();
            assert!(e.0.contains("not wider than the 6 mm tool"), "{}", e.0);
            assert!(check(&straight_inlay(InlayPart::Female, StraightInlayParams { margin, ..StraightInlayParams::default() })).is_ok());
        }
        let shape = [square(0.0, 40.0)];
        let ops = compute(
            &straight_inlay(InlayPart::Female, StraightInlayParams { margin: 0.0, ..StraightInlayParams::default() }),
            "Cut",
            &Geometry::Regions(&shape),
        )
        .unwrap();
        assert_eq!(ops.len(), 1);
    }

    /// A shape the tool fits nowhere is refused as a pocket's is, the plug's part too.
    #[test]
    fn a_straight_inlay_refuses_shapes_the_tool_fits_nowhere() {
        let small = [Region { outer: ring(2.0, 2.0, 4.05, false), holes: Vec::new() }];
        for part in [InlayPart::Female, InlayPart::Male, InlayPart::Both] {
            let e = compute(&straight_inlay(part, StraightInlayParams::default()), "Cut", &Geometry::Regions(&small)).unwrap_err();
            assert!(e.0.contains("too large for every selected area"), "{part:?}: {}", e.0);
        }
    }

    /// Shapes and holes rounding takes away are said.
    #[test]
    fn a_straight_inlay_says_what_rounding_left_out() {
        let big = Region { outer: ring(0.0, 0.0, 50.0, false), holes: vec![ring(10.0, 10.0, 5.0, true)] };
        let tiny = Region { outer: ring(60.0, 0.0, 5.0, false), holes: Vec::new() };
        let ops = compute(&straight_inlay(InlayPart::Both, StraightInlayParams::default()), "Cut", &Geometry::Regions(&[big, tiny])).unwrap();
        let warned = &ops[0].toolpath.warnings;
        assert!(warned.iter().any(|w| w.contains("shapes left out of the inlay: 1, and holes filled: 1")), "{warned:?}");
    }
}

#[cfg(test)]
mod moulding_tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    /// A cove 6 mm wide and 6 mm deep, as drawn: x away from the rail, y up, its top at 10.
    fn cove() -> Vec<Vec2> {
        [(0.0, 10.0), (2.0, 9.5), (4.0, 8.0), (5.5, 6.0), (6.0, 4.0)].map(|(x, y)| Vec2::new(x, y)).to_vec()
    }

    fn moulding(rough: Option<Tool>) -> Kind {
        Kind::Moulding(MouldingParams { section_sketch: Some(1), rough_tool: rough, stepover: 0.2, ..MouldingParams::default() })
    }

    fn cut(kind: &Kind, regions: &[Region]) -> Result<Vec<Op>, RoutingError> {
        let section = cove();
        compute(kind, "Edge", &Geometry::Moulding { regions, lines: &[], section: &section })
    }

    /// Round a panel, the finish stays within the section's width and the tool's radius outside
    /// it, reaches the section's depth, and never cuts the panel's top.
    #[test]
    fn a_moulding_finishes_its_section_round_a_panel() {
        let panel = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let ops = cut(&moulding(None), &panel).unwrap();
        assert_eq!(ops.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Edge"]);
        let r = MouldingParams::default().tool.diameter / 2.0;
        // The ball's centre stands a radius and a sample of the map past the foot.
        let reach = 6.0 + r * 1.25 + 0.05;
        let moves: Vec<Vec3> = ops[0].toolpath.passes.iter().flat_map(|p| p.moves.iter().filter(|m| !m.rapid).map(|m| m.to)).collect();
        assert!(!moves.is_empty());
        let deepest = moves.iter().map(|m| m.z).fold(f64::INFINITY, f64::min);
        assert!((-6.0 - 0.05..-5.0).contains(&deepest), "deepest {deepest}");
        for m in &moves {
            assert!(m.x > -reach && m.x < 60.0 + reach && m.y > -reach && m.y < 40.0 + reach, "{m:?} out of reach");
            let inside = m.x > r + 0.05 && m.x < 60.0 - r - 0.05 && m.y > r + 0.05 && m.y < 40.0 - r - 0.05;
            assert!(!(inside && m.z < -0.05), "{m:?} cuts into the panel's top");
        }
        assert!(ops[0].toolpath.notes.iter().any(|n| n.contains("past the section's foot")));
    }

    /// A roughing tool adds a roughing operation before the finish, each named for its part. A
    /// 3 mm end mill: one as wide as the 6 mm section fits nowhere between its slope and the stock.
    #[test]
    fn a_moulding_roughs_first_with_a_roughing_tool() {
        let rough = Tool { kind: ToolKind::EndMill, diameter: 3.0, pass_depth: 3.0, stepover: 0.4, ..Tool::default() };
        let ops = cut(&moulding(Some(rough)), &[rectangle(0.0, 0.0, 60.0, 40.0)]).unwrap();
        assert_eq!(ops.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Edge (roughing)", "Edge (finishing)"]);
        assert_eq!(ops[0].tool.kind, ToolKind::EndMill);
        // The names follow a rename, the roughing's too.
        let renamed = renamed(&moulding(None), &ops, "Crown");
        assert_eq!(renamed.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Crown (roughing)", "Crown (finishing)"]);
    }

    /// A flat finishing tool and a stepover out of range are refused, each saying why; no section
    /// is left for computing to ask for.
    #[test]
    fn a_moulding_refuses_what_it_cannot_cut() {
        let no_section = Kind::Moulding(MouldingParams::default());
        // No section passes the settings' check, as a template's does; computing it asks for one.
        assert!(check(&no_section).is_ok());
        let flat = Kind::Moulding(MouldingParams {
            section_sketch: Some(1),
            tool: Tool { kind: ToolKind::EndMill, ..MouldingParams::default().tool },
            ..MouldingParams::default()
        });
        assert!(check(&flat).unwrap_err().0.contains("ball nose"));
        let wide = Kind::Moulding(MouldingParams { section_sketch: Some(1), stepover: 1.5, ..MouldingParams::default() });
        assert!(check(&wide).unwrap_err().0.contains("stepover"));
    }
}

#[cfg(test)]
mod finishing {
    use super::*;
    use crate::{Job, ToolpathDef, ToolpathId};

    fn end_mill(d: f64) -> Tool {
        Tool { diameter: d, pass_depth: 2.0, ..Tool::default() }
    }

    fn def(id: u64, name: &str, p: PocketParams) -> ToolpathDef {
        ToolpathDef {
            copies: None,
            enabled: true,
            side: Default::default(),
            id: ToolpathId(id),
            name: name.into(),
            sources: vec![],
            inputs: None,
            kind: Kind::Pocket(p),
        }
    }

    /// A 60 × 40 mm area with a 5 mm slot off one side: the 8 mm tool fits the area only.
    fn area() -> Vec<Region> {
        vec![Region {
            outer: cad_geom::ring::Ring::new(
                [[0.0, 0.0], [60.0, 0.0], [60.0, 18.0], [80.0, 18.0], [80.0, 23.0], [60.0, 23.0], [60.0, 40.0], [0.0, 40.0]]
                    .iter()
                    .map(|&[x, y]| Vec2::new(x, y))
                    .collect(),
            ),
            holes: vec![],
        }]
    }

    #[test]
    fn a_finishing_pocket_cuts_the_rough_pockets_corners_slot_and_walls_at_its_depth_and_no_floor() {
        let rough = PocketParams { tool: end_mill(8.0), depth: 5.0, start_depth: 1.0, allowance: 0.5, ..PocketParams::default() };
        // Its own depth is not read: it cuts to the rough pocket's.
        let finish = PocketParams { tool: end_mill(3.0), depth: 2.0, rest_from: Some(ToolpathId(1)), ..PocketParams::default() };
        let job = Job { toolpaths: vec![def(1, "Panel (roughing)", rough), def(2, "Panel (finishing)", finish.clone())], merges: vec![] };
        let cut = job.resolved(job.toolpaths[1].clone(), Clone::clone);
        let regions = area();
        let ops = compute(&cut.kind, &cut.name, &Geometry::Regions(&regions)).unwrap();
        assert_eq!(ops.len(), 1, "one tool, one toolpath");
        assert_eq!((ops[0].name.as_str(), ops[0].tool.diameter), ("Panel (finishing)", 3.0));
        let mut deepest = 0.0_f64;
        let (mut slot, mut walls) = (false, false);
        for w in ops[0].toolpath.passes.iter().flat_map(|p| p.moves.windows(2)) {
            let (a, b) = (w[0].to, w[1].to);
            for k in 0..=8 {
                let q = a + (b - a) * (f64::from(k) / 8.0);
                if q.z >= -1.0 {
                    continue; // above the start depth: not cutting
                }
                let d = regions[0].edge_distance(Vec2::new(q.x, q.y));
                assert!(d > 1.5 - 0.03, "{q:?} is in the part");
                assert!(d < 4.0 + 0.5 + 1.5 + 0.1, "{q:?} is on the floor the rough pocket cleared");
                deepest = deepest.min(q.z);
                slot |= q.x > 62.0;
                walls |= q.x < 30.0 && (d - 1.5).abs() < 0.05;
            }
        }
        assert!((deepest + 6.0).abs() < 1e-9, "down to the rough pocket's 5 mm from its 1 mm start: {deepest}");
        assert!(slot && walls, "the slot the rough tool can't enter, and the walls to size");
        // Alone, without the job, it cannot be computed.
        let alone = compute(&Kind::Pocket(finish), "F", &Geometry::Regions(&regions)).unwrap_err();
        assert!(alone.0.contains("computed in its job"), "{}", alone.0);
        let more = PocketParams { more_tools: vec![end_mill(1.5)], ..PocketParams::default() };
        let job = Job {
            toolpaths: vec![def(1, "R", PocketParams::default()), def(2, "F", PocketParams { rest_from: Some(ToolpathId(1)), ..more })],
            merges: vec![],
        };
        let cut = job.resolved(job.toolpaths[1].clone(), Clone::clone);
        assert!(compute(&cut.kind, "F", &Geometry::Regions(&regions)).unwrap_err().0.contains("one tool"));
    }

    #[test]
    fn a_finishing_pocket_after_a_two_tool_pocket_cuts_what_both_left() {
        let both = PocketParams { tool: end_mill(8.0), more_tools: vec![end_mill(3.0)], depth: 5.0, allowance: 0.3, ..PocketParams::default() };
        let one = PocketParams { more_tools: vec![], ..both.clone() };
        let finish = PocketParams { tool: end_mill(1.5), rest_from: Some(ToolpathId(1)), ..PocketParams::default() };
        let regions = area();
        let length = |rough: PocketParams| {
            let job = Job { toolpaths: vec![def(1, "R", rough), def(2, "F", finish.clone())], merges: vec![] };
            let cut = job.resolved(job.toolpaths[1].clone(), Clone::clone);
            compute(&cut.kind, "F", &Geometry::Regions(&regions)).unwrap()[0].toolpath.cut_length()
        };
        assert!(length(both) < length(one));
    }
}
