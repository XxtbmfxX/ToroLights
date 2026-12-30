# ADR-001: Stack de ToroLights

**Fecha:** 2026-12-27
**Estado:** Aceptado el 2026-12-27
**Autor:** T0R0

## Contexto

Un servidor propio controla dos ampolletas Dairu (Tuya, WiFi) por la red local, y una app para Android y Windows lo maneja. El primer hito es solo **encender y apagar**. Después vienen brillo y color, timers, acceso desde fuera de casa y sincronía con música y pantalla.

Punto de partida: `Sistema de luces inteligentes propuesta 4+1.md`. Este documento cierra las tecnologías y corrige algunos de sus supuestos.

| Condición | Valor |
| --- | --- |
| Teléfono | Galaxy S20 FE 5G, Android 13 (API 33), arm64 |
| Proxmox | Sin acceso todavía; no bloquea el primer hito |
| Ampolletas | Vinculadas a Smart Life, sin claves locales |
| Experiencia en Rust | Básica o superior |

## Stack

| Parte | Herramienta | Versión | Motivo |
| --- | --- | --- | --- |
| Servidor | Rust, tokio, axum | axum 0.8 | Un solo ejecutable de bajo consumo |
| Protocolo Tuya | `rustuya` | `=0.4.7` | Declara 3.1 a 3.5, latido, reconexión y descubrimiento |
| Datos | SQLite con `rusqlite` (`bundled`) | 0.44 | Un archivo, sin servicio aparte. Se agrega con los timers |
| App | Tauri | 2.13 | Un código para Android y Windows. La versión 3 está en alfa |
| Interfaz | React, TypeScript, Vite | Fijar al crear la app | Ya conocidos |
| Claves y diagnóstico | TinyTuya | Última estable | Solo en el PC; no se despliega |
| Acceso externo | Tailscale | Fase posterior | No exige abrir puertos |
| Despliegue | Contenedor LXC con systemd | Fase posterior | Mientras tanto, el servidor corre en Windows |

Repositorio: un workspace de Cargo con `server`, `app` y `common` (tipos compartidos).

## Decisiones

### 1. La librería Tuya va detrás de una interfaz propia

`rustuya` es un proyecto activo, pero lo mantiene casi una sola persona y tiene poca adopción. El resto del servidor depende de una interfaz propia (`LightDriver`), con una implementación real y otra simulada para las pruebas.

- **Alternativas:** `rust-async-tuyapi` (menos actividad; soporte de 3.5 sin confirmar) y TinyTuya como proceso auxiliar (muy probado, agrega Python).
- **Criterio de cambio:** si `rustuya` no enciende y apaga las ampolletas de forma estable, TinyTuya pasa a estar detrás de la misma interfaz.

### 2. Un único dueño de la conexión por ampolleta

Una sola tarea maneja la conexión de cada ampolleta. Teléfono y PC siempre pasan por el servidor. En tuya-local hay un reporte de conexiones casi simultáneas que dejaron un equipo 3.4 sin responder hasta cortarle la energía.

### 3. Una orden termina cuando la ampolleta confirma

En `rustuya`, un resultado correcto significa que la orden quedó en cola, no que la luz cambió. El servidor espera el nuevo estado antes de responder. Si no llega dentro del plazo, informa "sin confirmar".

El plazo de envío por defecto es de 5 s y se reduce para cumplir la meta de 1 s. Al vencer con la ampolleta desconectada, la orden no debe ejecutarse más tarde: una luz que se enciende sola minutos después es peor que un error visible.

### 4. Las órdenes son absolutas

La API recibe "encender" o "apagar", nunca "alternar". Así, repetir una orden tras un fallo de red no invierte el resultado.

### 5. En la app, la red la maneja Rust

La interfaz llama a un comando de Tauri y Rust hace la petición HTTP. Esto evita el bloqueo de HTTP sin cifrar en el WebView y los problemas de CORS. Se confirma con un APK de *release*, no solo en desarrollo.

### 6. Seguridad mínima desde el inicio

- Las claves locales viven solo en el servidor, fuera de Git, y no aparecen en los registros.
- El servidor escucha en `127.0.0.1` hasta que exista un token. Para abrirlo a la red local, el token es obligatorio.
- El puerto nunca se publica en el router.

## Correcciones a la propuesta 4+1

| La propuesta dice | Lo encontrado |
| --- | --- |
| Cada ampolleta acepta una sola conexión | Varía por equipo. Se mantiene como regla de diseño |
| El control local sigue sin internet | No está garantizado: algunos equipos Tuya dejan de responder. Hay que probarlo |
| Reemplazar el firmware exige desoldar | No siempre; existe un método por WiFi, poco probable en equipos nuevos. Sigue descartado |
| `rustuya` en `tomasgvivo/rustuya` | Es un fork. El original es `3735943886/rustuya` |
| `tuya-rs` como alternativa | El crate `tuya-rs` de crates.io es otro proyecto, distinto de `skibon02/tuya-rs` |

## Casos límite que se prueban

| Caso | Resultado esperado |
| --- | --- |
| Ampolleta cortada en la pared | Error visible en la app; reconexión al volver la energía |
| Orden enviada mientras está desconectada | Falla dentro del plazo y no se ejecuta después |
| Clave o versión incorrecta | Mensaje distinto de "desconectada" |
| Smart Life abierta en el teléfono | Se registra si ocupa la conexión |
| Cambio de IP de la ampolleta | Se redescubre; además, IP reservada en el router |
| Dos órdenes opuestas seguidas | Gana la última |
| Router sin internet, con y sin corte de energía | Se anota el comportamiento real |
| APK de *release* en el S20 FE | Llega al servidor por WiFi |
| Android 17 (emulador) | La app pide el permiso de red local |

## Alertas de compatibilidad

- **Android 17:** la plantilla de Tauri apunta a API 37, que exige `ACCESS_LOCAL_NETWORK`. Tauri solo lo declara en *debug*; en *release* hay que declararlo y pedirlo. No afecta al S20 FE con Android 13.
- **Descubrimiento:** usa UDP 6666, 6667 y 7000. En Proxmox, el contenedor debe estar en la misma red que las ampolletas, sin NAT.
- **Ráfagas:** algunos equipos Tuya se reinician si reciben demasiadas órdenes. La tasa se mide antes de comprometer la sincronía.
- **Volver a vincular** una ampolleta cambia su clave local.

## Estado de la verificación

Actualizado el 2026-12-28.

**Comprobado, con ampolletas simuladas:** encender y apagar desde el navegador, la app de Windows y el emulador con Android 17, ambas en *release*. El APK se compila en Windows sin WSL2, aunque el Modo de desarrollador esté apagado. El permiso de red local se pide y funciona.

**Comprobado contra una ampolleta falsa con protocolo 3.3:** confirmación, desconexión, clave incorrecta y órdenes simultáneas.

**Pendiente:** ampolletas Dairu reales (versión de protocolo, puntos de datos y tiempo de respuesta), app en el S20 FE, descubrimiento en la red y consumo de memoria.

## Orden de trabajo del primer hito

1. **Claves.** Obtenerlas con el asistente de TinyTuya y el portal de desarrollador de Tuya. Las fuentes no coinciden sobre el centro de datos para Chile: probar Western America y luego Eastern America. El periodo de prueba vence, pero las claves obtenidas siguen sirviendo.
2. **Prueba real.** Leer el estado, encender y apagar con TinyTuya; repetir con `rustuya`. **Aquí se confirma o se cambia la librería.**
3. **Servidor.** API de estado, encendido y apagado, con ampolleta simulada en las pruebas.
4. **App en Windows** y luego **APK de *release* en el S20 FE**. Si Tauri falla en el teléfono, la alternativa es Flutter y el servidor no cambia.

**Hito cumplido:** ambas ampolletas se encienden y apagan desde el teléfono y el PC, con confirmación en menos de 1 segundo dentro de la casa.

## Fuentes

- [rustuya](https://github.com/3735943886/rustuya) y [TinyTuya](https://github.com/jasonacox/tinytuya)
- [tuya-local](https://github.com/make-all/tuya-local), [conexiones simultáneas (#6054)](https://github.com/make-all/tuya-local/issues/6054) y [localtuya (#624)](https://github.com/rospogrigio/localtuya/issues/624)
- [Permiso de red local en Android](https://developer.android.com/privacy-and-security/local-network-permission)
- [Tauri](https://github.com/tauri-apps/tauri) y [su documentación](https://v2.tauri.app)
- [tuya-cloudcutter](https://github.com/tuya-cloudcutter/tuya-cloudcutter)
- Centros de datos de Tuya: [guía para Home Assistant](https://github.com/tuya/tuya-home-assistant/blob/main/docs/regions_dataCenters.md) y [apps OEM](https://developer.tuya.com/en/docs/iot/oem-app-data-center-distributed?id=Kafi0ku9l07qb)
