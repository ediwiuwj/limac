; Kernel de prueba hecho a mano (AIR) con funciones visibles que escriben en memoria (efectos secundarios y void):
;   [[visible]] void escribir_suma(device uint *out, uint i) { out[i] = i + 10; }
;   [[visible]] void escribir_doble(device uint *out, uint i) { out[i] = i * 2 + 1; }
; llvm-as-18 tabla_funciones_efectos.ll -o tabla_funciones_efectos.bc
; TAHOE_GPU_VISIBLES=escribir_suma,escribir_doble tahoe-gpu probar tabla_funciones_efectos.bc tabla_funciones_efectos
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx15.0.0"

declare i32 @air.get_size_visible_function_table(ptr addrspace(1))
declare ptr @air.get_function_pointer_visible_function_table(ptr addrspace(1), i32)

define void @escribir_suma(ptr addrspace(1) %out, i32 %i) {
  %v = add i32 %i, 10
  %p = getelementptr inbounds i32, ptr addrspace(1) %out, i32 %i
  store i32 %v, ptr addrspace(1) %p, align 4
  ret void
}

define void @escribir_doble(ptr addrspace(1) %out, i32 %i) {
  %d = mul i32 %i, 2
  %v = add i32 %d, 1
  %p = getelementptr inbounds i32, ptr addrspace(1) %out, i32 %i
  store i32 %v, ptr addrspace(1) %p, align 4
  ret void
}

define void @tabla_funciones_efectos(ptr addrspace(1) noundef %out, ptr addrspace(1) %ops, <2 x i32> noundef %id) {
entry:
  %x = extractelement <2 x i32> %id, i64 0
  %y = extractelement <2 x i32> %id, i64 1
  %fila = mul i32 %y, 64
  %i = add i32 %fila, %x
  %n = call i32 @air.get_size_visible_function_table(ptr addrspace(1) %ops)
  %k = urem i32 %i, %n
  %fp = call ptr @air.get_function_pointer_visible_function_table(ptr addrspace(1) %ops, i32 %k)
  %sin = icmp eq ptr %fp, null
  br i1 %sin, label %fin, label %llamar

llamar:
  call void %fp(ptr addrspace(1) %out, i32 %i)
  br label %fin

fin:
  ret void
}

!air.kernel = !{!0}
!0 = !{ptr @tabla_funciones_efectos, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"uint", !"air.arg_name", !"out"}
!4 = !{i32 1, !"air.visible_function_table", !"air.location_index", i32 1, i32 1, !"air.read", !"air.arg_type_name", !"visible_function_table", !"air.arg_name", !"ops"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint2", !"air.arg_name", !"id"}
