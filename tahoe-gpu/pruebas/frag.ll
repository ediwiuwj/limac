; Prueba de render hecha a mano (AIR): tahoe-gpu probar-render vert.bc frag.bc (tras llvm-as).
; Fragment: lee el color de destino ([[color(0)]] como argumento) y cambia rojo por azul.
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx15.0.0"

define <4 x float> @frag(<4 x float> noundef %dst) {
entry:
  %s = shufflevector <4 x float> %dst, <4 x float> %dst, <4 x i32> <i32 2, i32 1, i32 0, i32 3>
  ret <4 x float> %s
}

!air.fragment = !{!0}
!0 = !{ptr @frag, !1, !2}
!1 = !{!3}
!3 = !{!"air.render_target", i32 0, i32 0, !"air.arg_type_name", !"float4", !"air.arg_name", !"c"}
!2 = !{!4}
!4 = !{i32 0, !"air.render_target", i32 0, i32 0, !"air.arg_type_name", !"float4", !"air.arg_name", !"dst"}
