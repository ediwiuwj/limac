# Trap cruzado: posible bug de Bash 3.2

## Estado

**Corregido en la rama Metal con un parche en memoria (23 de diciembre de 2026).**
El fallo es de Apple Bash 3.2.57, no del emulador. `tahoe-run` corrige ese bash
al cargarlo; el binario en disco no cambia. Ver «Parche en memoria» al final.
Con `TAHOE_SIN_PARCHE_BASH=1` se carga el bash original y el fallo 139 vuelve.

Historia de la investigación:

El coordinador observó FAIL 139 en `trap_cruzado`, revisión `80cb7ab`,
Actions run `42583758088` (23/24 regresiones y PTY aprobado). Se reprodujo
localmente con el ELF ya construido en ese run y el Bash de Recovery existente:

```bash
n=0
trap 'n=$((n+1)); kill -USR2 $$' USR1
trap 'n=$((n+10))' USR2
kill -USR1 $$
test "$n" = 11 && printf OK
```

## Evidencia verificada

Con `TAHOE_TRACE=1`, la reproducción local terminó con código 139. Conteos
sobre `/tmp/tahoe-cross-trace.log` (log local, no incorporado al repositorio):

- 1 syscall `kill` Darwin USR1 (30).
- 20 118 syscalls `kill` Darwin USR2 (31).
- 20 119 invocaciones `sigreturn`, estilo 30.
- 60 362 invocaciones `sigprocmask`.
- Ningún `sigreturn` con UC_RESET_ALT_STACK ni UC_SET_ALT_STACK.

La secuencia inicial y repetida es `kill USR2 → sigreturn30 → sigprocmask
SIG_BLOCK → consultas de máscara → kill USR2`. No muestra acumulación de marcos
Linux de entrega sin retornar; la recurrencia visible está en llamadas Bash.
La ausencia de esas formas de sigreturn **no prueba por sí sola** ausencia de
cualquier salto no local.

Una segunda reproducción usó `bash -x` y añadió una guardia antes del kill del
trap USR1: `if test "$n" -gt 3; then exit 77; fi`. Terminó con código 77 y mostró:

```text
+ kill -USR1 347525
++ n=1
++ test 1 -gt 3
++ kill -USR2 347525
+++ n=2
+++ test 2 -gt 3
+++ kill -USR2 347525
++++ n=3
++++ test 3 -gt 3
++++ kill -USR2 347525
+++++ n=4
+++++ test 4 -gt 3
+++++ exit 77
```

No se observa ejecutar el cuerpo `n=$((n+10))` antes de la salida acotada.

## Fuente Apple fijada y contraste con el binario

Fuente consultada y verificada en revisión inmutable:
[Apple Bash trap.c, 51bf3fc6f26e9517c3a2e4bc3d208f9b39b87178](https://github.com/apple-oss-distributions/bash/blob/51bf3fc6f26e9517c3a2e4bc3d208f9b39b87178/bash-3.2/trap.c).

- `run_pending_traps`, línea 268: borra `catch_flag` al entrar.
- Línea 326: ejecuta el cuerpo con `parse_and_execute`.
- Línea 331: borra `pending_traps[sig]` **después** de ejecutar el cuerpo.
- `trap_handler`, líneas 363–364: establece `catch_flag=1` e incrementa la
  pendiente de la señal recibida; línea 373 permite ejecutar pendientes.

Se desensamblaron bytes del Bash exacto usado, sin compilar ni modificarlo.
El frame recurrente del diagnóstico, `0x10003e84b`, es el retorno de una llamada
al ejecutor del cuerpo en `0x10003e846`. El borrado de la entrada pendiente
aparece después, en `0x10003e85b`. Esto concuerda con la secuencia de la fuente;
no se afirma identidad de revisión del binario por disponer de esa fuente.

El mismo script ejecutado con `/bin/dash` original de esa Recovery, sobre el
mismo emulador, terminó con salida 0 y marcador `DASH_CRUZADO_OK`. Es un
contraste útil, no una reproducción independiente de Bash sobre macOS nativo.

## Interpretación y siguiente validación

La hipótesis respaldada por esas observaciones es que USR2 vuelve a activar
`catch_flag` mientras Bash todavía ejecuta el cuerpo USR1 y conserva su entrada
pendiente. Una nueva exploración de pendientes vuelve a ejecutar USR1 antes de
que se borre su entrada, produciendo recursión de comandos y agotamiento de pila.

Falta una reproducción de referencia independiente para clasificarlo como bug
confirmado de Bash, y falta la validación cruzada de entrega/contexto en
`signalprobe` que ejecuta el coordinador. No se ha ejecutado ese probe en esta
investigación. Bloquear artificialmente todas las señales mientras una esté
bloqueada no sería una corrección legítima de las máscaras Darwin/POSIX.

## Parche en memoria (rama Metal, 23 de diciembre de 2026)

`run_pending_traps` corre el cuerpo del trap con `parse_and_execute` y solo
después pone `pending_traps[sig] = 0` (instrucción en `0x10003e85b`). Si una
señal anidada llega mientras corre el cuerpo, la siguiente vuelta vuelve a ver
la misma señal pendiente y repite el trap hasta agotar la pila.

`tahoe-run/nucleo/src/parche_bash.rs` reordena los 54 bytes de `savestring`
que empiezan en `__TEXT+0x3e810`: mantiene `trap_list[sig]` en `r12`, llama a
`strlen`, `xmalloc` y `strcpy` con los mismos destinos y añade
`andl $0, pending_traps[sig]` antes de `parse_and_execute`. Así la entrada se
borra antes de correr el trap, como hacen las versiones nuevas de bash.

`load_macho` lo aplica al segmento `__TEXT` de cada Mach-O, pero solo cambia
algo si encuentra los 54 bytes exactos y las instrucciones vecinas esperadas.
Esto cubre el `/bin/bash` x86_64 de macOS 26.7.4 y el de Recovery, que tienen
las mismas direcciones. Cualquier otro binario queda igual.

- Desactivarlo: `TAHOE_SIN_PARCHE_BASH=1`.
- Ver cuándo se aplica: `TAHOE_TRACE=1` escribe
  «parche de traps cruzados de bash 3.2 aplicado».

Validación en la VM de Cursor (macOS 26.7.4 completo, `rustc 1.100.1`):
`cargo test --lib` 212/212; `probar-shell.py` 26/26 con `trap_cruzado`
aprobado; la misma orden con `TAHOE_SIN_PARCHE_BASH=1` termina con 139;
señales externas aprobadas y PTY 4/4 en primer plano. Log:
`tools/colab/logs/metal_cursor_parche_bash.out`.
