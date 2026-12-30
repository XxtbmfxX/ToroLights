# ToroLights

Enciende, apaga y renombra ampolletas Tuya por la red local, sin Smart Life. Un servidor en Rust guarda las claves y habla con las ampolletas; una app para Windows y Android le da las órdenes.

- [Obtener las claves](docs/obtener-claves.md)
- [Usar el servidor](docs/servidor.md), incluida la [vinculación por código QR](docs/servidor.md#vincular-el-teléfono-con-un-código-qr) y el [inicio con Windows](docs/servidor.md#iniciar-con-windows)
- [Contrato de la API](docs/api.md) y [decisiones](docs/ADR-001-stack.md)

Con dos o más luces, la app ofrece además el control **Todas**.

Los [timers](docs/servidor.md#timers) (encender, apagar, apagado gradual y amanecer) los ejecuta el servidor, mientras su equipo esté encendido.

## Desarrollo

Requiere Rust y Node. Para Android, también el SDK, el NDK y `JAVA_HOME`. Los comandos de `npm` se ejecutan en `app/`, después de `npm install`.

| Tarea | Comando |
| --- | --- |
| Servidor sin ampolletas | `cargo run -p torolights-server -- run --simulate` |
| Pruebas | `cargo test --workspace` y `npm test` |
| App de Windows | `npm run tauri dev` |
| Instalador de Windows | `npm run tauri build` |
| APK para el teléfono | `npm run tauri android build -- --apk --target aarch64` |

Para usar la interfaz en el navegador, con el servidor en marcha:

```powershell
$env:TOROLIGHTS_TOKEN = cargo run -q -p torolights-server -- token
npm run dev
```

Se abre en `http://localhost:1420`. Vite agrega el token, así que no llega al navegador; por eso no permite `--host` mientras esté definido. `TOROLIGHTS_SERVER` cambia la dirección del servidor.

El APK se firma con la clave de depuración de este PC. Una actualización compilada en otro equipo exige desinstalar la app primero.

## Música (experimental)

La pestaña "Música" hace que las luces de color sigan lo que suena. Al detener, vuelven como estaban.

- **Audio del PC** (app de Windows): captura lo que sale por el dispositivo de salida predeterminado.
- **Audio del teléfono** (app de Android): el tono sale de la carátula de lo que suena (o del título si no hay) y el ritmo, del audio cuando la app que reproduce permite capturarlo. Sigue funcionando en segundo plano, con una notificación.
  - El ritmo necesita Android 10 o posterior, permiso para grabar audio (no usa el micrófono) y aceptar la captura de pantalla completa que pide Android.
  - La carátula necesita acceso a notificaciones. Si Android no deja activarlo en una app instalada a mano, permita los "ajustes restringidos" en la información de la app.
  - Spotify, entre otras, no permite capturar su audio: ahí las luces solo siguen la carátula.
  - En Android 15 o posterior, bloquear el teléfono puede detener la captura.
- El audio, los títulos y las carátulas no se guardan ni salen del equipo: al servidor solo llegan colores.
- **Fotosensibilidad:** los cambios están suavizados y limitados, pero no use esta función cerca de personas sensibles a la luz.

Estado al 2026-12-29: el audio del PC funciona bien; el del teléfono funciona con aplicaciones distintas de Spotify, que solo funciona en parte. Queda anotado que la función del teléfono pide muchos permisos.
