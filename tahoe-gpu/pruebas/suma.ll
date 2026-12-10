; Kernel de prueba hecho a mano (AIR): b[id] = a[id] + 7.
; llvm-as suma.ll -o suma.bc && TAHOE_GPU_DESPLAZAR=2140 tahoe-gpu probar suma.bc suma
; prueba los buffers enlazados en un desplazamiento sin alinear (setBuffer:offset:).
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx15.0.0"

define void @suma(ptr addrspace(1) noundef %a, ptr addrspace(1) noundef %b, i32 noundef %id) {
entry:
  %pa = getelementptr inbounds i32, ptr addrspace(1) %a, i32 %id
  %x = load i32, ptr addrspace(1) %pa, align 4
  %y = add i32 %x, 7
  %pb = getelementptr inbounds i32, ptr addrspace(1) %b, i32 %id
  store i32 %y, ptr addrspace(1) %pb, align 4
  ret void
}

!air.kernel = !{!0}
!0 = !{ptr @suma, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"uint", !"air.arg_name", !"a"}
!4 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"uint", !"air.arg_name", !"b"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint", !"air.arg_name", !"id"}
