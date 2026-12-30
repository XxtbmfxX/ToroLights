# Obtener las claves de las ampolletas

Se hace una sola vez por ampolleta, desde tu PC con Windows. Pasos contrastados con la [guía de TinyTuya](https://github.com/jasonacox/tinytuya#setup-wizard---getting-local-keys) el 2026-12-27. Tuya cambia su portal con frecuencia: si una pantalla no coincide, detente y revisa la guía original.

**No desvincules las ampolletas de Smart Life.** Al volver a agregarlas cambia su clave.

## Antes de empezar

- Las ampolletas funcionan en Smart Life y están encendidas en la pared.
- Tu cuenta de Smart Life es una cuenta normal, no de invitado. Tuya puede borrar las de invitado al vincularlas.
- El PC está en la misma red que las ampolletas.

## 1. Crear el proyecto en Tuya

1. Crea una cuenta en [iot.tuya.com](https://iot.tuya.com/). Si pregunta el tipo de cuenta, elige **Skip this step**.
2. Entra en **Cloud** y crea un proyecto con **Create Cloud Project**.
3. En el centro de datos elige **Western America**. Si en el paso 2 no aparecen tus ampolletas, cambia a **Eastern America**: las fuentes de Tuya no coinciden para Chile.
4. Salta el asistente de configuración.
5. En **Service API**, comprueba que estén **IoT Core** y **Authorization**. Si falta alguno, agrégalo con **Go to Authorize**. Desactiva antes el bloqueador de ventanas emergentes.

## 2. Vincular Smart Life

1. En el proyecto, abre **Devices**, luego **Link Tuya App Account** y **Add App Account**.
2. Elige **Automatic** y **Read Only Status**. Aparece un código QR.
3. En Smart Life, abre la pestaña **Yo** y toca el icono de escanear, arriba a la derecha. Escanea el código.
4. Comprueba que tus dos ampolletas aparezcan en la lista.

## 3. Descargar las claves

En PowerShell, dentro de una carpeta temporal **fuera del proyecto**:

```powershell
mkdir "$env:TEMP\claves-tuya"; cd "$env:TEMP\claves-tuya"
uvx tinytuya wizard
```

El asistente pide cuatro datos:

| Dato | Dónde está |
| --- | --- |
| API Key | **Overview** del proyecto, *Access ID/Client ID* |
| API Secret | **Overview** del proyecto, *Access Secret/Client Secret* |
| Device ID | Escribe `scan` |
| Region | `us` para Western America, `us-e` para Eastern America |

Si pregunta por **DP Name mappings**, cualquiera de las dos respuestas sirve. Al terminar ofrece consultar el estado de las ampolletas: responde que sí. Así también se guardan su IP y su versión. Si Windows pregunta por el firewall, permite el acceso solo en redes **privadas**.

El asistente **muestra las claves en pantalla**. No compartas capturas de ese paso ni pegues el resultado en un chat.

## 4. Pasarlas a ToroLights

Cierra Smart Life en el teléfono, porque puede ocupar la conexión local de la ampolleta. Desde la carpeta del proyecto:

```powershell
cargo run --release -p torolights-server -- import-devices "$env:TEMP\claves-tuya\devices.json"
cargo run --release -p torolights-server -- run
```

Cuando las luces respondan, borra la carpeta temporal. Contiene las claves y el acceso a tu proyecto de Tuya:

```powershell
cd ~; Remove-Item -Recurse "$env:TEMP\claves-tuya"
```

## Quién conoce cada secreto

| Secreto | Dónde queda | Quién no lo ve |
| --- | --- | --- |
| Clave local de cada ampolleta | Solo en el servidor | La app, el navegador, Git y los registros |
| Token de ToroLights | En el servidor y en la parte nativa de la app | La interfaz, después de guardarlo |
| API Key y API Secret de Tuya | En ningún lugar, tras borrar la carpeta | ToroLights nunca los pide |

La app no contiene claves: le pide al servidor "enciende esta luz" y se identifica con el token. Si pierdes el teléfono, cambias el token y las claves siguen a salvo.

El servidor guarda las claves en un archivo dentro de tu usuario de Windows, sin cifrado adicional. Alguien con acceso a tu sesión podría leerlas.

## Si algo falla

- **No aparecen dispositivos:** prueba el otro centro de datos.
- **Error de permisos o suscripción:** el periodo de prueba de **IoT Core** dura un mes y se extiende gratis desde el portal. Las claves ya obtenidas siguen sirviendo.
- **`light_auth_failed`:** la clave cambió porque se volvió a vincular la ampolleta. Repite los pasos 3 y 4.
