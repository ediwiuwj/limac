; Prueba del enlace de funciones externas (linkedFunctions): tahoe-gpu probar-render vert.bc frag_externa.bc cambiar_rb.bc
; La función enlazada, con otro nombre y una global constante (para probar el enlace de módulos).
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx15.0.0"

@orden = internal addrspace(2) constant [4 x i32] [i32 2, i32 1, i32 0, i32 3]

define <4 x float> @cambiar_rb(<4 x float> %c) {
entry:
  %p = getelementptr inbounds [4 x i32], ptr addrspace(2) @orden, i64 0, i64 0
  %i0 = load i32, ptr addrspace(2) %p, align 4
  %r = extractelement <4 x float> %c, i32 %i0
  %b = extractelement <4 x float> %c, i32 0
  %t = insertelement <4 x float> %c, float %r, i32 0
  %u = insertelement <4 x float> %t, float %b, i32 2
  ret <4 x float> %u
}
