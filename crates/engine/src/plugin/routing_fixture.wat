;; A command plugin that drives a whole routing job, encoded from the command-world WIT with
;; wasm-tools 1.254.0 like fixture.wat, with one difference: instead of one box command it runs
;; the eight commands of a routing job in order — the stock, the tool, a sketch with a closed
;; rectangle on the stock's plane, the profile toolpath over that rectangle, the regenerate that
;; waits, and the list that reads the job back. No command group and no folder: every command
;; acts on the open design alone. Each call passes 0 as the reply's out area, so the struct at 0
;; holds the last command's reply and the entry's `i32.const 0` return lifts to it: the run's
;; result is `routing.list`'s reply, read back through the plugin's own call.
(component
  (type $ty-__PACKAGE__/types@__VERSION__ (;0;)
    (instance
      (type (;0;) string)
      (export (;1;) "json" (type (eq 0)))
      (type $command-failure (record (field "command" string) (field "reason" string)))
      (export "command-failure" (type $command-failure-export (eq $command-failure)))
      (type $field-failure (record (field "field" string) (field "reason" string)))
      (export "field-failure" (type $field-failure-export (eq $field-failure)))
      (type $plugin-error (variant (case "permission-denied" string) (case "command-failed" $command-failure-export) (case "limit-exceeded" string) (case "invalid-manifest" $field-failure-export) (case "invalid-input" $field-failure-export) (case "trap" string) (case "cancelled") (case "unsupported" string)))
      (export "plugin-error" (type (eq $plugin-error)))
    )
  )
  (import "__PACKAGE__/types@__VERSION__" (instance $__PACKAGE__/types@__VERSION__ (;0;) (type $ty-__PACKAGE__/types@__VERSION__)))
  (alias export $__PACKAGE__/types@__VERSION__ "json" (type $json (;1;)))
  (alias export $__PACKAGE__/types@__VERSION__ "plugin-error" (type $plugin-error (;2;)))
  (type $ty-__PACKAGE__/commands@__VERSION__ (;3;)
    (instance
      (alias outer 1 $json (type (;0;)))
      (export (;1;) "json" (type (eq 0)))
      (alias outer 1 $plugin-error (type (;2;)))
      (export (;3;) "plugin-error" (type (eq 2)))
      (type (;4;) (result 1 (error 3)))
      (type (;5;) (func (param "command" string) (param "args" 1) (result 4)))
      (export (;0;) "run" (func (type 5)))
    )
  )
  (import "__PACKAGE__/commands@__VERSION__" (instance $__PACKAGE__/commands@__VERSION__ (;1;) (type $ty-__PACKAGE__/commands@__VERSION__)))
  (core module $main (;0;)
    (type (;0;) (func (param i32 i32 i32 i32 i32)))
    (type (;1;) (func (param i32 i32 i32 i32) (result i32)))
    (type (;2;) (func (param i32 i32 i32 i32)))
    (import "__PACKAGE__/commands@__VERSION__" "run" (func $run (;0;) (type 0)))
    (memory (;0;) 1)
    (table 1 funcref)
    (global $heap (;0;) (mut i32) i32.const 4096)
    (export "memory" (memory 0))
    (export "cabi_realloc" (func $realloc))
    (export "__PACKAGE__/entry@__VERSION__#execute" (func $execute))
    (func $realloc (;1;) (type 1) (param i32 i32 i32 i32) (result i32)
      (local $at i32)
      global.get $heap
      local.tee $at
      local.get 3
      i32.add
      i32.const 7
      i32.add
      i32.const -8
      i32.and
      global.set $heap
      local.get $at
    )
    ;; One command call: the host writes the reply's result struct at 0.
    (func $call (;2;) (type 2) (param i32 i32 i32 i32)
      local.get 0
      local.get 1
      local.get 2
      local.get 3
      i32.const 0
      call $run
    )
    ;; The job, in order. The sketch is the design's first feature, so its id is 1.
    (func $execute (;3;) (type 1) (param i32 i32 i32 i32) (result i32)
      i32.const 512
      i32.const 17
      i32.const 2048
      i32.const 41
      call $call
      i32.const 640
      i32.const 16
      i32.const 2176
      i32.const 48
      call $call
      i32.const 768
      i32.const 13
      i32.const 2304
      i32.const 14
      call $call
      i32.const 896
      i32.const 23
      i32.const 2432
      i32.const 35
      call $call
      i32.const 1024
      i32.const 13
      i32.const 2560
      i32.const 2
      call $call
      i32.const 1152
      i32.const 24
      i32.const 2688
      i32.const 68
      call $call
      i32.const 1280
      i32.const 27
      i32.const 2816
      i32.const 13
      call $call
      i32.const 1408
      i32.const 12
      i32.const 2944
      i32.const 2
      call $call
      i32.const 0
    )
    (data (;0;) (i32.const 512) "routing.job_setup")
    (data (;1;) (i32.const 640) "routing.tool.add")
    (data (;2;) (i32.const 768) "sketch.create")
    (data (;3;) (i32.const 896) "sketch.rectangle.center")
    (data (;4;) (i32.const 1024) "sketch.finish")
    (data (;5;) (i32.const 1152) "routing.toolpath.profile")
    (data (;6;) (i32.const 1280) "routing.toolpath.regenerate")
    (data (;7;) (i32.const 1408) "routing.list")
    (data (;8;) (i32.const 2048) "{\22width\22:300,\22height\22:200,\22thickness\22:18}")
    (data (;9;) (i32.const 2176) "{\22name\22:\22Bit\22,\22kind\22:\22end_mill\22,\22diameter\22:6.35}")
    (data (;10;) (i32.const 2304) "{\22plane\22:\22XY\22}")
    (data (;11;) (i32.const 2432) "{\22center\22:[30,15],\22corner\22:[50,25]}")
    (data (;12;) (i32.const 2560) "{}")
    (data (;13;) (i32.const 2688) "{\22tool\22:\22Bit\22,\22sources\22:[{\22type\22:\22profiles\22,\22sketch\22:1,\22loops\22:[]}]}")
    (data (;14;) (i32.const 2816) "{\22wait\22:true}")
    (data (;15;) (i32.const 2944) "{}")
    (@producers
      (processed-by "wit-component" "0.254.0")
    )
  )
  (core module $wit-component-shim-module (;1;)
    (type (;0;) (func (param i32 i32 i32 i32 i32)))
    (table (;0;) 1 1 funcref)
    (export "0" (func 0))
    (export "$imports" (table 0))
    (func (;0;) (type 0) (param i32 i32 i32 i32 i32)
      local.get 0
      local.get 1
      local.get 2
      local.get 3
      local.get 4
      i32.const 0
      call_indirect (type 0)
    )
    (@producers
      (processed-by "wit-component" "0.254.0")
    )
  )
  (core module $wit-component-fixup (;2;)
    (type (;0;) (func (param i32 i32 i32 i32 i32)))
    (import "" "0" (func (;0;) (type 0)))
    (import "" "$imports" (table (;0;) 1 1 funcref))
    (elem (;0;) (i32.const 0) func 0)
    (@producers
      (processed-by "wit-component" "0.254.0")
    )
  )
  (core instance $wit-component-shim-instance (;0;) (instantiate $wit-component-shim-module))
  (alias export $__PACKAGE__/types@__VERSION__ "json" (type $"#type4 json" (@name "json") (;4;)))
  (alias export $__PACKAGE__/types@__VERSION__ "plugin-error" (type $"#type5 plugin-error" (@name "plugin-error") (;5;)))
  (alias core export $wit-component-shim-instance "0" (core func $indirect-__PACKAGE__/commands@__VERSION__-run (;0;)))
  (core instance $__PACKAGE__/commands@__VERSION__ (;1;)
    (export "run" (func $indirect-__PACKAGE__/commands@__VERSION__-run))
  )
  (core instance $main (;2;) (instantiate $main
      (with "__PACKAGE__/commands@__VERSION__" (instance $__PACKAGE__/commands@__VERSION__))
    )
  )
  (alias core export $main "memory" (core memory $memory (;0;)))
  (alias core export $wit-component-shim-instance "$imports" (core table $"shim table" (;0;)))
  (alias export $__PACKAGE__/commands@__VERSION__ "run" (func $run (;0;)))
  (alias core export $main "cabi_realloc" (core func $realloc (;1;)))
  (core func $"#core-func2 indirect-__PACKAGE__/commands@__VERSION__-run" (@name "indirect-__PACKAGE__/commands@__VERSION__-run") (;2;) (canon lower (func $run) (memory $memory) (realloc $realloc) string-encoding=utf8))
  (core instance $fixup-args (;3;)
    (export "$imports" (table $"shim table"))
    (export "0" (func $"#core-func2 indirect-__PACKAGE__/commands@__VERSION__-run"))
  )
  (core instance $fixup (;4;) (instantiate $wit-component-fixup
      (with "" (instance $fixup-args))
    )
  )
  (type (;6;) (result $"#type4 json" (error $"#type5 plugin-error")))
  (type (;7;) (func (param "entry" string) (param "params" $"#type4 json") (result 6)))
  (alias core export $main "__PACKAGE__/entry@__VERSION__#execute" (core func $__PACKAGE__/entry@__VERSION__#execute (;3;)))
  (func $execute (;1;) (type 7) (canon lift (core func $__PACKAGE__/entry@__VERSION__#execute) (memory $memory) (realloc $realloc) string-encoding=utf8))
  (instance $command
    (export "json" (type $json))
    (export "plugin-error" (type $plugin-error))
    (export "execute" (func $execute)))
  (export "__PACKAGE__/entry@__VERSION__" (instance $command))
)