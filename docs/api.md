# Contrato entre la app y el servidor

Los tipos viven en `common/src/lib.rs`. Puerto por defecto: `7420`.

Todas las rutas, salvo `/api/health`, exigen `Authorization: Bearer <token>`.

| Ruta | Cuerpo | Respuesta correcta |
| --- | --- | --- |
| `GET /api/health` | — | `{"name":"torolights","version":"0.1.0"}` |
| `GET /api/lights` | — | `[{"id":"desk","name":"Escritorio","power":"on","link":"online"}]` |
| `PUT /api/lights/{id}/power` | `{"power":"on"}` | La luz con el estado **confirmado** por la ampolleta |
| `PUT /api/lights/{id}/name` | `{"name":"Sofá"}` | La luz con su nombre nuevo |
| `PUT /api/lights/{id}/state` | `{"power":"on","brightness":40}` | La luz con el estado **confirmado** |
| `GET /api/scenes` | — | `[{"id":"reading","name":"Lectura","state":{...}}]` |
| `PUT /api/scenes/custom` | `{"light":"desk"}` | La escena guardada con el estado actual de esa luz |

- `power`: `"on"`, `"off"` o `null` si la ampolleta aún no informó su estado.
- `link`: `"online"`, `"offline"` o `"auth_failed"` (clave o versión incorrecta).
- `name`: se le quitan los espacios de los extremos; debe quedar con 1 a 32 caracteres y sin caracteres de control. El servidor lo guarda y el `id` no cambia. Con `--simulate` se olvida al reiniciar.
- `brightness` (1 a 100), `temperature` (0 cálida a 100 fría), `color` (`{"hue":0-359,"saturation":0-100}`) y `mode` (`"white"` o `"color"`) son opcionales en cada luz: **si no aparece, la luz no lo admite** (o aún no lo informó). En modo color, `brightness` es el brillo del color.
- `id` es un nombre público. La respuesta nunca incluye la clave local, el ID de Tuya ni la IP.

## Cambios de estado y escenas

`PUT /api/lights/{id}/state` recibe cualquier combinación de `power`, `brightness`, `temperature`, `color` y `mode`; lo que no va no cambia. Debe traer al menos un campo.

- `color` pasa la luz a color; `temperature` la pasa a blanco. `{"mode":"white"}` vuelve al blanco sin más cambios.
- No se pueden combinar blanco (`temperature` o `"mode":"white"`) y color (`color` o `"mode":"color"`): `bad_request`.
- `brightness` sin otra indicación se aplica a lo que la luz esté mostrando.
- Cambiar estos valores no enciende la luz: para eso incluya `"power":"on"`.
- Si la luz no admite algún campo, no se envía nada y responde `unsupported`.

Las escenas son estados con nombre: `reading` ("Lectura"), `cinema` ("Cine"), `sleep` ("Dormir") y, si el usuario la guardó, `custom` ("Mi escena"). El servidor no las aplica: la app envía su `state` a cada luz por `/state`, quitando lo que esa luz no admite. Con `--simulate`, la escena guardada se olvida al reiniciar.

Los errores responden `{"code":"...","message":"..."}`:

| Código HTTP | `code` | Cuándo |
| --- | --- | --- |
| 400 | `bad_request` | Cuerpo inválido |
| 400 | `invalid_name` | El nombre no cumple las reglas |
| 400 | `unsupported` | La luz no admite lo que se pide |
| 400 | `too_many_timers` | Ya hay 32 timers |
| 404 | `timer_not_found` | No existe ese timer |
| 401 | `unauthorized` | Token ausente o incorrecto |
| 404 | `light_not_found` | No existe ese `id` |
| 404 | `sync_not_found` | No existe esa sesión de música o ya terminó |
| 502 | `light_auth_failed` | La ampolleta rechaza la clave o la versión |
| 503 | `light_offline` | La ampolleta no está conectada |
| 504 | `not_confirmed` | Se envió la orden, pero no llegó la confirmación |
| 500 | `internal` | Error del servidor |

## Timers

Los ejecuta el servidor con su hora local; funcionan sin la app, mientras el equipo esté encendido y sin suspender.

| Ruta | Cuerpo | Respuesta correcta |
| --- | --- | --- |
| `GET /api/timers` | — | `Timer[]` |
| `POST /api/timers` | `TimerSpec` | El `Timer` creado |
| `PUT /api/timers/{id}` | `TimerSpec` completo | El `Timer` reemplazado |
| `DELETE /api/timers/{id}` | — | Los `Timer[]` que quedan |

```json
{"id":1,"spec":{"kind":"sunrise","light":"desk","time":"07:00","duration_minutes":30,
 "days":["mon","fri"],"enabled":true},"next":"2026-03-02T06:30","running":false}
```

| Campo de `TimerSpec` | Valor |
| --- | --- |
| `kind` | `on`, `off`, `sleep` (apagado gradual) o `sunrise` (amanecer) |
| `light` | `id` de una luz; ausente, todas |
| `time` | `"HH:MM"`. En `on`, `off` y `sleep` es el **inicio**; en `sunrise`, el **final**: cuando la luz queda completa |
| `in_minutes` | 0 a 720. Solo `sleep`, en lugar de `time`, y sin días |
| `duration_minutes` | 1 a 120. Obligatorio en `sleep` y `sunrise`, prohibido en los demás |
| `days` | `mon` a `sun`; vacío u omitido, una sola vez. En `sunrise` es el día de `time` |
| `enabled` | `true` si se omite |

- `next` es el próximo **inicio** en hora local (o `null` si está desactivado); `running` indica un apagado gradual o amanecer en curso.
- Admite 32 timers como máximo. Se responde solo después de guardarlos.
- `PUT` vuelve a armar el timer (`in_minutes` cuenta desde ese momento) y detiene lo que estuviera haciendo, igual que `DELETE`.
- Un timer sin días se desactiva al empezar (o al omitirse).
- Una orden de `power` o `state` (también una escena) detiene lo que un timer estuviera haciendo con esa luz, y solo con ella.

## Sincronía con música (experimental)

El equipo que reproduce analiza el audio; al servidor solo llegan colores.

| Ruta | Cuerpo | Respuesta correcta |
| --- | --- | --- |
| `POST /api/sync` | — | `{"session":123,"lights":["desk"]}` |
| `PUT /api/sync/{session}` | `{"seq":0,"hue":200,"saturation":90,"brightness":40}` | `204`, sin cuerpo |
| `DELETE /api/sync/{session}` | — | `204`, con las luces ya restauradas |

- La sesión toma las luces conectadas que admiten color (si no hay ninguna, `unsupported`). Hay una sola: una nueva reemplaza a la anterior.
- Cada cuadro enciende la luz en modo color. El servidor responde sin esperar a la ampolleta. Descarta los cuadros atrasados (`seq` no mayor que el último), los que llegan antes de 100 ms y los que encuentran la luz ocupada; nunca los encola.
- `hue` 0 a 359, `saturation` 0 a 100, `brightness` 1 a 100. El límite de destellos se aplica siempre: por cuadro, el brillo cambia como máximo 8 puntos, el tono 12 grados y la saturación 10 puntos. El primer cuadro desde que arranca el servidor parte de un brillo de 10; las sesiones siguientes continúan desde el último brillo enviado.
- Al detener, o tras 3 segundos sin cuadros, cada luz vuelve al encendido, brillo, temperatura o color que tenía. En una luz que estaba en blanco, el color guardado queda con el último de la sincronía. Se completa aunque la app se desconecte, y durante el segundo siguiente la luz ignora cuadros nuevos.
- La sesión no toma una luz sobre la que un timer está actuando, y un timer que empieza la saca de inmediato.
- Una orden de `power` o `state` sobre una luz, o un paso de timer, la saca de la sesión sin restaurarla. Manual gana a timer y timer gana a sincronía.
- Sin luces o sin sesión, un cuadro responde `sync_not_found` y no cambia nada.

## Comandos de Tauri

La interfaz los llama con `invoke`; Rust hace la petición. El token nunca vuelve a la interfaz.

| Comando | Argumentos | Devuelve |
| --- | --- | --- |
| `get_connection` | — | `{"address":"http://192.168.1.10:7420"}` o `null` |
| `save_connection` | `address`, `token` | Nada. Comprueba la conexión antes de guardar |
| `forget_connection` | — | Nada |
| `scan_connection` | — | Solo Android. `true` si conectó con el código, `false` si se cerró el escáner |
| `list_lights` | — | `Light[]` |
| `set_power` | `id`, `power` | `Light` |
| `rename_light` | `id`, `name` | `Light` |
| `set_state` | `id`, `change` | `Light` |
| `list_scenes` | — | `Scene[]` |
| `save_scene` | `light` | `Scene` |
| `list_timers` | — | `Timer[]` |
| `create_timer` | `spec` | `Timer` |
| `update_timer` | `id`, `spec` | `Timer` |
| `delete_timer` | `id` | `Timer[]` |
| `start_music` | — | Nada. Captura y envía colores hasta detenerla |
| `stop_music` | — | Nada |
| `music_status` | — | `{"running","silent","art","levels","color","ended"}`; sin audio |
| `notification_access` | — | Android: `true` o `false`. En otros, `null` |
| `open_notification_access` | — | Nada. Abre los ajustes de Android |

Los comandos fallan con `{"code":"...","message":"..."}`: los códigos de arriba más `not_configured`, `invalid_address`, `server_unreachable`, `timeout`, `storage`, `invalid_qr` y `scanner_unavailable`. `start_music` puede fallar además con `capture_denied`, `capture_unsupported` o `capture_unavailable`. `ended` es `sync_ended`, `capture_ended` o un código de error.
