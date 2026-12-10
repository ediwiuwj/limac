; Kernel de prueba hecho a mano (AIR) con un argument buffer anidado (tier 1):
;   struct Dentro { device float *datos; texture2d<float> t; };
;   struct Fuera { constant Dentro *d; device float *extra; };
;   b[i] = f.d->datos[i] + f.extra[i] + f.d->t.read(id).x,  i = id.y * 64 + id.x
; llvm-as argumentos_anidados.ll -o argumentos_anidados.bc && tahoe-gpu probar argumentos_anidados.bc argumentos_anidados
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx15.0.0"

declare { <4 x float>, i8 } @air.read_texture_2d.v4f32(ptr addrspace(1), ptr addrspace(2), <2 x i32>, i32, i32)
declare ptr addrspace(2) @air.get_read_sampler()

define void @argumentos_anidados(ptr addrspace(2) noundef %f, ptr addrspace(1) noundef %b, <2 x i32> noundef %id) {
entry:
  %d = load ptr addrspace(2), ptr addrspace(2) %f, align 8
  %pe = getelementptr inbounds i8, ptr addrspace(2) %f, i64 8
  %extra = load ptr addrspace(1), ptr addrspace(2) %pe, align 8
  %datos = load ptr addrspace(1), ptr addrspace(2) %d, align 8
  %pt = getelementptr inbounds i8, ptr addrspace(2) %d, i64 8
  %tex = load ptr addrspace(1), ptr addrspace(2) %pt, align 8
  %x = extractelement <2 x i32> %id, i64 0
  %y = extractelement <2 x i32> %id, i64 1
  %fila = mul i32 %y, 64
  %i = add i32 %fila, %x
  %pd = getelementptr inbounds float, ptr addrspace(1) %datos, i32 %i
  %v1 = load float, ptr addrspace(1) %pd, align 4
  %px = getelementptr inbounds float, ptr addrspace(1) %extra, i32 %i
  %v2 = load float, ptr addrspace(1) %px, align 4
  %rs = call ptr addrspace(2) @air.get_read_sampler()
  %r = call { <4 x float>, i8 } @air.read_texture_2d.v4f32(ptr addrspace(1) %tex, ptr addrspace(2) %rs, <2 x i32> %id, i32 0, i32 0)
  %rv = extractvalue { <4 x float>, i8 } %r, 0
  %rx = extractelement <4 x float> %rv, i64 0
  %t1 = fadd float %v1, %v2
  %t2 = fadd float %t1, %rx
  %pb = getelementptr inbounds float, ptr addrspace(1) %b, i32 %i
  store float %t2, ptr addrspace(1) %pb, align 4
  ret void
}

!air.kernel = !{!0}
!0 = !{ptr @argumentos_anidados, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.indirect_buffer", !"air.buffer_size", i32 16, !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 2, !"air.struct_type_info", !6, !"air.arg_type_size", i32 16, !"air.arg_type_align_size", i32 8, !"air.arg_type_name", !"Fuera", !"air.arg_name", !"f"}
!4 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"float", !"air.arg_name", !"b"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint2", !"air.arg_name", !"id"}
!6 = !{i32 0, i32 8, i32 0, !"Dentro*", !"d", !"air.indirect_argument", !7, i32 8, i32 8, i32 0, !"float*", !"extra", !"air.indirect_argument", !8}
!7 = !{i32 0, !"air.indirect_buffer", !"air.buffer_size", i32 16, !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 2, !"air.struct_type_info", !9, !"air.arg_type_size", i32 16, !"air.arg_type_align_size", i32 8, !"air.arg_type_name", !"Dentro", !"air.arg_name", !"d"}
!8 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"float", !"air.arg_name", !"extra"}
!9 = !{i32 0, i32 8, i32 0, !"float*", !"datos", !"air.indirect_argument", !10, i32 8, i32 8, i32 0, !"texture2d<float, read>", !"t", !"air.indirect_argument", !11}
!10 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"float", !"air.arg_name", !"datos"}
!11 = !{i32 1, !"air.texture", !"air.location_index", i32 1, i32 1, !"air.read", !"air.arg_type_name", !"texture2d<float, read>", !"air.arg_name", !"t"}
