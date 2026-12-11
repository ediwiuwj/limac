; Kernel de prueba hecho a mano (AIR) que lee una textura multimuestra (texture2d_ms<float>):
;   uint n = t.get_num_samples();
;   out[i] = t.read(id, id.x % n).x + float(n);
; llvm-as-18 textura_ms.ll -o textura_ms.bc && tahoe-gpu traducir textura_ms.bc
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx15.0.0"

declare i32 @air.get_num_samples_texture_2d_ms(ptr addrspace(1))
declare { <4 x float>, i8 } @air.read_texture_2d_ms.v4f32(ptr addrspace(1), <2 x i32>, i32)

define void @textura_ms(ptr addrspace(1) noundef %t, ptr addrspace(1) noundef %out, <2 x i32> noundef %id) {
entry:
  %x = extractelement <2 x i32> %id, i64 0
  %y = extractelement <2 x i32> %id, i64 1
  %fila = mul i32 %y, 64
  %i = add i32 %fila, %x
  %n = call i32 @air.get_num_samples_texture_2d_ms(ptr addrspace(1) %t)
  %s = urem i32 %x, %n
  %r = call { <4 x float>, i8 } @air.read_texture_2d_ms.v4f32(ptr addrspace(1) %t, <2 x i32> %id, i32 %s)
  %v = extractvalue { <4 x float>, i8 } %r, 0
  %rx = extractelement <4 x float> %v, i64 0
  %nf = uitofp i32 %n to float
  %res = fadd float %rx, %nf
  %po = getelementptr inbounds float, ptr addrspace(1) %out, i32 %i
  store float %res, ptr addrspace(1) %po, align 4
  ret void
}

!air.kernel = !{!0}
!0 = !{ptr @textura_ms, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.texture", !"air.location_index", i32 0, i32 1, !"air.read", !"air.arg_type_name", !"texture2d_ms<float, read>", !"air.arg_name", !"t"}
!4 = !{i32 1, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"float", !"air.arg_name", !"out"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint2", !"air.arg_name", !"id"}
