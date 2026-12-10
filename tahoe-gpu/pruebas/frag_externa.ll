; Prueba del enlace de funciones externas (linkedFunctions): tahoe-gpu probar-render vert.bc frag_externa.bc cambiar_rb.bc
; Fragment que llama a una función externa (tinte.MTL_VISIBLE_FN_REF); se resuelve con la única enlazada.
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx15.0.0"

declare <4 x float> @tinte.MTL_VISIBLE_FN_REF(<4 x float>)

define <4 x float> @frag_externa(<4 x float> noundef %dst) {
entry:
  %s = call <4 x float> @tinte.MTL_VISIBLE_FN_REF(<4 x float> %dst)
  ret <4 x float> %s
}

!air.fragment = !{!0}
!0 = !{ptr @frag_externa, !1, !2}
!1 = !{!3}
!3 = !{!"air.render_target", i32 0, i32 0, !"air.arg_type_name", !"float4", !"air.arg_name", !"c"}
!2 = !{!4}
!4 = !{i32 0, !"air.render_target", i32 0, i32 0, !"air.arg_type_name", !"float4", !"air.arg_name", !"dst"}
