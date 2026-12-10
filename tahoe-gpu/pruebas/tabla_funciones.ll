; Kernel de prueba hecho a mano (AIR) con una tabla de funciones visibles:
;   [[visible]] uint sumar(uint a, uint b) { return a + b; }  [[visible]] uint multiplicar(uint a, uint b) { return a * b; }
;   out[i] = is_null(ops) ? ~0 : (n = ops.size()) == 0 ? ~1 : (f = ops[i % n]) == nullptr ? ~2 : f(i, 3)
; llvm-as tabla_funciones.ll -o tabla_funciones.bc
; TAHOE_GPU_VISIBLES=sumar,multiplicar tahoe-gpu probar tabla_funciones.bc tabla_funciones
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx15.0.0"

declare i1 @air.is_null_visible_function_table(ptr addrspace(1))
declare i32 @air.get_size_visible_function_table(ptr addrspace(1))
declare ptr @air.get_function_pointer_visible_function_table(ptr addrspace(1), i32)

define i32 @sumar(i32 %a, i32 %b) {
  %r = add i32 %a, %b
  ret i32 %r
}

define i32 @multiplicar(i32 %a, i32 %b) {
  %r = mul i32 %a, %b
  ret i32 %r
}

define void @tabla_funciones(ptr addrspace(1) noundef %out, ptr addrspace(1) %ops, <2 x i32> noundef %id) {
entry:
  %x = extractelement <2 x i32> %id, i64 0
  %y = extractelement <2 x i32> %id, i64 1
  %fila = mul i32 %y, 64
  %i = add i32 %fila, %x
  %nula = call i1 @air.is_null_visible_function_table(ptr addrspace(1) %ops)
  br i1 %nula, label %fin, label %tam

tam:
  %n = call i32 @air.get_size_visible_function_table(ptr addrspace(1) %ops)
  %vacia = icmp eq i32 %n, 0
  br i1 %vacia, label %fin, label %buscar

buscar:
  %k = urem i32 %i, %n
  %fp = call ptr @air.get_function_pointer_visible_function_table(ptr addrspace(1) %ops, i32 %k)
  %sin = icmp eq ptr %fp, null
  br i1 %sin, label %fin, label %llamar

llamar:
  %r = call i32 %fp(i32 %i, i32 3)
  br label %fin

fin:
  %v = phi i32 [ -1, %entry ], [ -2, %tam ], [ -3, %buscar ], [ %r, %llamar ]
  %po = getelementptr inbounds i32, ptr addrspace(1) %out, i32 %i
  store i32 %v, ptr addrspace(1) %po, align 4
  ret void
}

!air.kernel = !{!0}
!0 = !{ptr @tabla_funciones, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"uint", !"air.arg_name", !"out"}
!4 = !{i32 1, !"air.visible_function_table", !"air.location_index", i32 1, i32 1, !"air.read", !"air.arg_type_name", !"visible_function_table", !"air.arg_name", !"ops"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint2", !"air.arg_name", !"id"}
