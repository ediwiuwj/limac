; Prueba de render hecha a mano (AIR): tahoe-gpu probar-render vert.bc frag.bc (tras llvm-as).
; Vertex: la posición sale de un storage buffer (para probar también los desplazamientos sin alinear).
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx15.0.0"

define <4 x float> @vert(ptr addrspace(1) noundef %p, i32 noundef %vid) {
entry:
  %q = getelementptr inbounds <4 x float>, ptr addrspace(1) %p, i32 %vid
  %v = load <4 x float>, ptr addrspace(1) %q, align 16
  ret <4 x float> %v
}

!air.vertex = !{!0}
!0 = !{ptr @vert, !1, !2}
!1 = !{!3}
!3 = !{!"air.position", !"air.arg_type_name", !"float4", !"air.arg_name", !"pos"}
!2 = !{!4, !5}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 16, !"air.arg_type_align_size", i32 16, !"air.arg_type_name", !"float4", !"air.arg_name", !"p"}
!5 = !{i32 1, !"air.vertex_id", !"air.arg_type_name", !"uint", !"air.arg_name", !"vid"}
