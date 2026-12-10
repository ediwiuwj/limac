; Kernel de prueba hecho a mano (AIR) con un argument buffer (tier 1):
;   struct Args { device float *datos; texture2d<float> t; sampler s; };
;   b[i] = a.datos[i] + a.t.read(id).x + a.t.sample(a.s, (id + 0.5) / 512).y,  i = id.y * 64 + id.x
; llvm-as argumentos.ll -o argumentos.bc && tahoe-gpu probar argumentos.bc argumentos
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx15.0.0"

declare { <4 x float>, i8 } @air.read_texture_2d.v4f32(ptr addrspace(1), ptr addrspace(2), <2 x i32>, i32, i32)
declare { <4 x float>, i8 } @air.sample_texture_2d.v4f32(ptr addrspace(1), ptr addrspace(2), <2 x float>, i1, <2 x i32>, i1, float, float, i32)
declare ptr addrspace(2) @air.get_read_sampler()

define void @argumentos(ptr addrspace(2) noundef %a, ptr addrspace(1) noundef %b, <2 x i32> noundef %id) {
entry:
  %datos = load ptr addrspace(1), ptr addrspace(2) %a, align 8
  %pt = getelementptr inbounds i8, ptr addrspace(2) %a, i64 8
  %tex = load ptr addrspace(1), ptr addrspace(2) %pt, align 8
  %ps = getelementptr inbounds i8, ptr addrspace(2) %a, i64 16
  %smp = load ptr addrspace(2), ptr addrspace(2) %ps, align 8
  %x = extractelement <2 x i32> %id, i64 0
  %y = extractelement <2 x i32> %id, i64 1
  %fila = mul i32 %y, 64
  %i = add i32 %fila, %x
  %pd = getelementptr inbounds float, ptr addrspace(1) %datos, i32 %i
  %d = load float, ptr addrspace(1) %pd, align 4
  %rs = call ptr addrspace(2) @air.get_read_sampler()
  %r = call { <4 x float>, i8 } @air.read_texture_2d.v4f32(ptr addrspace(1) %tex, ptr addrspace(2) %rs, <2 x i32> %id, i32 0, i32 0)
  %rv = extractvalue { <4 x float>, i8 } %r, 0
  %rx = extractelement <4 x float> %rv, i64 0
  %fx = uitofp i32 %x to float
  %fy = uitofp i32 %y to float
  %ux = fadd float %fx, 0.5
  %uy = fadd float %fy, 0.5
  %u = fdiv float %ux, 512.0
  %v = fdiv float %uy, 512.0
  %uv0 = insertelement <2 x float> undef, float %u, i64 0
  %uv = insertelement <2 x float> %uv0, float %v, i64 1
  %s = call { <4 x float>, i8 } @air.sample_texture_2d.v4f32(ptr addrspace(1) %tex, ptr addrspace(2) %smp, <2 x float> %uv, i1 true, <2 x i32> zeroinitializer, i1 true, float 0.0, float 0.0, i32 0)
  %sv = extractvalue { <4 x float>, i8 } %s, 0
  %sy = extractelement <4 x float> %sv, i64 1
  %t1 = fadd float %d, %rx
  %t2 = fadd float %t1, %sy
  %pb = getelementptr inbounds float, ptr addrspace(1) %b, i32 %i
  store float %t2, ptr addrspace(1) %pb, align 4
  ret void
}

!air.kernel = !{!0}
!0 = !{ptr @argumentos, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.indirect_buffer", !"air.buffer_size", i32 24, !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 2, !"air.struct_type_info", !6, !"air.arg_type_size", i32 24, !"air.arg_type_align_size", i32 8, !"air.arg_type_name", !"Args", !"air.arg_name", !"a"}
!4 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"float", !"air.arg_name", !"b"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint2", !"air.arg_name", !"id"}
!6 = !{i32 0, i32 8, i32 0, !"float*", !"datos", !"air.indirect_argument", !7, i32 8, i32 8, i32 0, !"texture2d<float, sample>", !"t", !"air.indirect_argument", !8, i32 16, i32 8, i32 0, !"sampler", !"s", !"air.indirect_argument", !9}
!7 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"float", !"air.arg_name", !"datos"}
!8 = !{i32 1, !"air.texture", !"air.location_index", i32 1, i32 1, !"air.sample", !"air.arg_type_name", !"texture2d<float, sample>", !"air.arg_name", !"t"}
!9 = !{i32 2, !"air.sampler", !"air.location_index", i32 2, i32 1, !"air.arg_type_name", !"sampler", !"air.arg_name", !"s"}
