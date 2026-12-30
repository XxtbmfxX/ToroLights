# Servidor

Es el único programa que conoce las claves de las ampolletas y se conecta con ellas. La app habla con él según [api.md](api.md).

Los ejemplos usan el ejecutable `torolights-server`. Desde el código: `cargo run -p torolights-server -- <comando>`.

## Probar sin ampolletas

```sh
torolights-server run --simulate
torolights-server token
```

El primer comando ofrece dos luces en memoria, "Escritorio" y "Velador". El segundo, en otra terminal, muestra el token que pide la app: también es obligatorio en modo simulado.

## Usar las ampolletas reales

1. Importe el `devices.json` que genera el asistente de TinyTuya:

   ```sh
   torolights-server import-devices ruta/devices.json
   ```

2. Borre `devices.json` y los demás archivos que dejó TinyTuya (`tinytuya.json`, `tuya-raw.json`, `snapshot.json`). Contienen claves y el servidor no los elimina.
3. Inicie el servidor con `torolights-server run`.

Volver a importar actualiza clave, IP y versión, y conserva el `id` público y el nombre: el que se haya puesto desde la app no se pierde. El nombre del archivo solo se usa para las luces nuevas. Las luces que no aparecen en el archivo nuevo se mantienen. Se importa todo equipo con una clave válida, aunque no sea una luz; para quitar uno, borre su bloque `[[lights]]` de `secrets.toml`. Reinicie el servidor después de cada cambio.

Si una luz se conecta pero no obedece, puede ser un modelo antiguo: cambie `power_dp = 20` por `power_dp = 1` en su bloque.

## Brillo, color y escenas

El servidor deduce lo que admite cada ampolleta de los puntos de datos que ella informa; con `power_dp = 1` (modelos antiguos) solo hay encendido y apagado.

| Punto de datos | Contenido |
| --- | --- |
| 21 | Modo: `white` o `colour` |
| 22 | Brillo del blanco, 10 a 1000 |
| 23 | Temperatura, 0 (cálida) a 1000 (fría) |
| 24 | Color `HHHHSSSSVVVV` en hexadecimal: tono 0 a 360, saturación y valor 0 a 1000 |

Son los habituales de Tuya, pero **no se han comprobado con las ampolletas reales**. Un color escrito en otro formato se ignora y la luz no ofrece color. Cada cambio se confirma solo cuando la ampolleta informa, después de la orden, todos los valores pedidos.

"Mi escena" se guarda en `scene.json`, en la carpeta de datos. No contiene secretos.

Si falta la IP o la versión, o si la IP cambia, el servidor busca la ampolleta en la red local por UDP (puertos 6666, 6667 y 7000).

## Timers

Los timers se crean desde la app (contrato en [api.md](api.md#timers)) y los ejecuta el servidor, sin el teléfono. Se guardan en `timers.json`, en la carpeta de datos; no contiene secretos. Con `--simulate` se olvidan al reiniciar.

- **Solo funcionan con el equipo encendido, sin suspender y con el servidor en marcha.** El servidor no despierta el equipo.
- **Hora.** Usan la zona horaria del sistema. En un contenedor Linux suele ser UTC: defina `TZ` (por ejemplo `TZ=America/Santiago`) o `/etc/localtime` y reinicie. Si el cambio de horario repite una hora, el timer actúa una vez; si la salta, actúa después del salto.
- **Atrasos.** Si al volver han pasado más de 5 minutos desde el inicio, esa vez se omite.
- **Apagado gradual.** Baja el brillo desde el actual hasta el mínimo y apaga. No enciende una luz apagada. Una luz sin brillo solo se apaga al final. La luz puede quedar con el brillo mínimo la próxima vez que se encienda.
- **Amanecer.** Empieza `duration_minutes` antes de la hora, con brillo mínimo y luz cálida, y llega al máximo a la hora. Una luz sin brillo solo se enciende a la hora.
- **Cortes.** Un apagado gradual o amanecer interrumpido por un reinicio o una suspensión continúa en el nivel que corresponde si su ventana sigue abierta.
- **Fallos.** Como máximo se envía un paso cada 5 segundos por luz. Lo que falla se reintenta hasta 2 minutos después del final y queda en el registro.
- **Órdenes manuales.** Detienen lo que un timer esté haciendo en esa luz.
- **Archivo dañado.** Se renombra a `timers.json.corrupt-N`, se avisa en el registro y se empieza sin timers.

## Música (experimental)

La app envía colores unas 8 veces por segundo (contrato en [api.md](api.md#sincronía-con-música-experimental)).

- El envío a cada ampolleta no espera confirmación; los errores se ignoran porque el cuadro siguiente reemplaza al anterior.
- El registro solo anota que la sincronía empezó o venció, y las restauraciones que fallan.
- **No se ha comprobado con ampolletas reales** cuántos cambios por segundo aceptan ni cuánto retraso se percibe.
- Si el servidor se detiene durante la sincronía, las luces quedan con el último color.

## Token

- `torolights-server token` lo muestra. Se crea en el primer uso, con 256 bits aleatorios.
- `torolights-server token --rotate` lo reemplaza. Reinicie el servidor y actualice cada app.

## Vincular el teléfono con un código QR

Con el servidor abierto a la red (ver más abajo), ejecute en otra terminal:

```sh
torolights-server pair
```

En la app de Android, toque **Escanear código QR**. No hay que escribir nada.

- El código contiene la dirección y el token: quien lo fotografíe puede manejar las luces. Ciérrelo al terminar.
- Si la dirección detectada no es la de su WiFi (por una VPN, por ejemplo), indíquela con `--host`. Si el servidor usa otro puerto, con `--port`.
- El escáner es el de Google Play Services. La primera vez puede necesitar internet. La app no pide permiso de cámara.

## Dónde viven los secretos

El archivo `secrets.toml` guarda el token y las claves **sin cifrar**. La opción `--data-dir` cambia su carpeta en todos los comandos.

| Sistema | Carpeta por defecto | Protección |
| --- | --- | --- |
| Windows | `%LOCALAPPDATA%\ToroLights` | Permisos heredados del perfil de usuario. El servidor no los comprueba |
| Linux | `$STATE_DIRECTORY`, `$XDG_DATA_HOME/torolights` o `~/.local/share/torolights` | Se crea con permisos `0600`. El servidor no arranca si otros usuarios pueden leerlo |

Las claves, el token y los ID de Tuya no aparecen en los registros ni en los errores. La API tampoco los entrega.

Lo que **no** queda protegido:

- Un administrador, o cualquier programa que se ejecute con su usuario, puede leer el archivo. También queda en las copias de seguridad.
- En Windows, una carpeta elegida con `--data-dir` fuera del perfil puede ser legible para otros usuarios.
- HTTP viaja sin cifrar: quien capture el tráfico de la red local puede obtener el token y manejar las luces. No obtiene las claves de las ampolletas.

## Abrirlo a la red local

Por defecto solo escucha en `127.0.0.1:7420`. Para usarlo desde el teléfono:

```sh
torolights-server run --listen 0.0.0.0:7420
```

Windows puede pedir permiso en el firewall: acéptelo solo para redes **privadas** y compruebe que la red WiFi esté marcada como privada. No publique el puerto en el router.

## Iniciar con Windows

Copie primero `torolights-server.exe` a una carpeta definitiva: el inicio automático apunta al programa desde el que se activa.

```sh
torolights-server autostart enable
torolights-server autostart status
torolights-server autostart disable
```

- Actúa solo sobre su usuario y no pide permisos de administrador. Agrega la entrada `ToroLights` en `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
- El servidor arranca al **iniciar sesión**, sin ventana (`conhost.exe --headless`), y siempre escucha en `0.0.0.0:7420`. Si usa `--data-dir`, se conserva.
- El registro queda en `server.log`, en la carpeta de datos. Se vacía en cada arranque y no contiene claves ni token.
- `enable` no inicia el servidor de inmediato y `disable` no detiene el que esté corriendo (ciérrelo desde el Administrador de tareas). Tras `token --rotate` o `import-devices`, reinícielo.
- Windows ignora órdenes de inicio de más de 260 caracteres; en ese caso `enable` falla y conviene usar rutas más cortas.
- Si desactiva la entrada en las aplicaciones de arranque del Administrador de tareas, `status` igual responde `enabled`.
- No hay ventana donde ver avisos: si el firewall pregunta, acéptelo solo para redes privadas.
- En otros sistemas, `autostart` solo avisa que funciona en Windows.

## Qué garantiza una orden

- Responde bien solo si la ampolleta informa el estado pedido después de recibir la orden. El estado guardado nunca basta; la orden se envía aunque parezca repetida.
- Sin confirmación en 1 segundo, responde `not_confirmed`. Sin conexión, responde `light_offline` y no envía la orden.
- Las órdenes a una misma luz se ejecutan en orden de llegada y gana la última. Una luz lenta no retrasa a otra.
- Si la app se desconecta, su orden se descarta si aún esperaba turno. Si ya se había enviado, puede cumplirse.

Límites conocidos:

- **`not_confirmed` no significa "no ocurrió".** Si el WiFi falla un momento con la conexión abierta, el sistema operativo puede entregar la orden segundos después.
- **Corte en la pared.** La ampolleta no avisa; puede figurar en línea hasta 12 segundos. Las órdenes de ese lapso responden `not_confirmed`.
- **Reconexión justo al enviar.** Si la conexión cae y la ampolleta se anuncia en la red en ese mismo instante, la orden podría salir por la conexión nueva, hasta unos 2 segundos después.
- **Confirmación equivocada.** El protocolo no indica a qué orden responde cada informe. Uno atrasado de una orden anterior podría confirmar otra igual.
- **Clave incorrecta.** `light_auth_failed` exige una respuesta ilegible o, en las versiones 3.4 y 3.5, que la ampolleta acepte la conexión sin completar el saludo inicial. Si solo guarda silencio en la versión 3.3, se ve como `not_confirmed`; si cierra la conexión, como `light_offline`.
