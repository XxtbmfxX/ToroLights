# Sistema de luces inteligentes: propuesta 4+1

24 dic 2026 · @T0R0

Este es un proyecto simple para aprender IoT: controlar tus dos ampolletas con un sistema propio. Un programa pequeño en Rust corre en la laptop con Proxmox y les habla por la red local, y una app nativa lo maneja desde Android y Windows 11. Parte de tres proyectos abiertos que ya resolvieron lo más difícil.

Si un concepto no te suena, empieza por Aprender IoT. El análisis de los proyectos que usamos como punto de partida está en Casos base, y las palabras clave en Glosario.

## El proyecto

**Problema.** Tus dos ampolletas Dairu dependen hoy de Smart Life. Los horarios, los datos y la forma de usarlas los decide un tercero, y no puedes hacer que sigan tu música o tus juegos.

**Visión.** Controlas tus luces desde el teléfono o el PC con un sistema que es tuyo, que casi no consume recursos y que puedes explicar de punta a punta.

**Objetivo.** Reemplazar Smart Life en el uso diario de las dos ampolletas antes de \[DEFINIR: fecha\]. Se cumple si pasas 14 días seguidos sin abrirla y las órdenes dentro de la casa tardan menos de 1 segundo. También exige que ningún timer falle y que el servidor use menos de 50 MB de memoria. Esos números son propuestas para discutir.

**Valor.** El foco es aprender IoT haciendo algo que vas a usar. También ganas autonomía sobre tus luces, práctica en Rust y una pieza real para tu portafolio.

**Alcance**

| Prioridad | Qué incluye |
| --- | --- |
| Obligatorio | Encender, apagar, brillo y color desde Android y Windows; los cuatro timers; funcionamiento local |
| Importante | Música del PC; acceso desde fuera de casa |
| Deseable | Video y juegos |
| Fuera por ahora | Voz y agentes, otras marcas, sensores, cámaras, varios usuarios, app en iPhone, publicar en Play Store |

## La base del proyecto

No partimos de cero. **IOT-Lights** aporta la sincronía con música y pantalla, y ya está en Rust. **tuya-light** aporta el modelo de servidor: una conexión permanente con cada ampolleta y claves bien guardadas. **tuya-music-sync** aporta la forma de medir y compensar el retraso.

Lo que ninguno documenta junto es lo que construiremos: timers que viven en un servidor siempre encendido, y una app nativa para Android y Windows. El detalle de cada uno, con sus límites y lo que tomamos, está en Casos base.

## Qué es Tuya y si es obligatorio

Tuya es la empresa que entrega la plataforma con la que muchas marcas venden dispositivos inteligentes. Aporta el programa interno, la nube y la app. Smart Life es una de sus apps, así que tu ampolleta Dairu habla el idioma de Tuya.

**Su nube no es obligatoria para el uso diario; su protocolo sí**, mientras conserves el programa interno original. Necesitas la nube una vez, para obtener la clave de cada ampolleta con una cuenta gratuita de desarrollador. Después las órdenes van directo por tu WiFi.

Hay dos formas de eliminar a Tuya por completo. Una es reemplazar el programa interno. En un caso documentado hubo que abrir la ampolleta y desoldar el chip con aire caliente, con riesgo de arruinarla. La otra es comprar ampolletas con programa abierto. Ninguna se justifica ahora.

Queda un matiz de privacidad: aunque la controles en local, la ampolleta puede seguir informando su estado a Tuya. Cuando el sistema esté estable, puedes probar a bloquear su salida a internet en el router y comprobar que siga respondiendo.

## Arquitectura 4+1

### Escenarios

La arquitectura 4+1 describe un sistema desde cuatro ángulos, unidos por escenarios de uso. Tres situaciones guían este diseño. Desde la cama pides que la luz se atenúe en 30 minutos y dejas el teléfono. Al despertar, la luz sube de a poco, aunque el servidor se haya reiniciado de noche. En el PC pones música y la luz la acompaña.

### Vista física

La laptop es el centro porque cada ampolleta acepta una sola conexión local a la vez. Si el teléfono, el PC y el servidor intentaran hablarle directo, se bloquearían entre ellos.

![Diagram: Solo la laptop les habla a las luces (vista física · equipos y conexiones)](images/chart-abc16722fbdea89f.png)

+ Teléfono Android · App nativa · Fuera de casa, por VPN
+ PC con Windows 11 · La misma app · Captura música y pantalla
+ Router · Une toda la red · Sin puertos abiertos
+ Laptop con Proxmox
  + Contenedor mínimo · API sin página web · Timers y escenas · Control de luces
+ Ampolletas Dairu · Cada una con su clave local · Una conexión local a la vez
+ Teléfono Android → Router: WiFi o VPN
+ PC con Windows 11 → Router: WiFi o cable
+ Router ↔ Laptop con Proxmox: cable
+ Router → Ampolletas Dairu: WiFi 2,4 GHz

Proxmox divide la laptop en computadores aislados y este sistema usa uno, llamado contenedor. Fuera de casa, el teléfono entra por una VPN: un túnel cifrado que lo hace comportarse como si siguiera en tu WiFi. Propongo Tailscale porque no exige abrir puertos, aunque un tercero coordina la conexión.

### Vista lógica

Esta vista muestra las responsabilidades, sin importar en qué equipo corren. El servidor tiene cuatro.

![Diagram: Toda orden pasa por el árbitro antes de llegar a la luz (vista lógica · partes del servidor)](images/chart-159ef10817f99b89.png)

+ Servidor en Rust
  + API · Recibe las órdenes
  + Árbitro (highlighted) · Decide cuál gana
  + Programador · Timers guardados en disco
  + Adaptador · Habla el idioma de Tuya
+ App · Android y Windows
+ Ampolletas · Aplican el cambio
+ App → API
+ API → Árbitro
+ API → Programador
+ Programador → Árbitro
+ Árbitro → Adaptador
+ Adaptador → Ampolletas

La **API** recibe las órdenes de la app. El **programador** guarda y ejecuta timers y atenuaciones. El **árbitro** resuelve choques: lo manual gana al timer, y el timer gana a la sincronía. El **adaptador** traduce órdenes generales, como “azul al 40 %”, al protocolo de Tuya. Si algún día compras otra marca, agregas un adaptador y lo demás no cambia.

### Vista de procesos

Esta vista muestra qué pasa en el tiempo. Los timers y la sincronía tienen ritmos opuestos. Un timer se guarda en disco apenas lo creas, así sobrevive a un reinicio y no depende del teléfono.

![Diagram: Después de confirmar, el teléfono ya no hace falta (vista de procesos · timer para dormir)](images/chart-8e47d22b9e2a2c44.png)

+ Teléfono
+ Servidor (highlighted)
+ Ampolleta
+ Teléfono → Servidor: 1. Atenuar en 30 minutos
+ 2\. Guarda la hora de término en disco
+ Servidor → Teléfono: 3. Confirmado
+ Ya puede apagarse
+ Servidor → Ampolleta: 4. Baja un poco el brillo
+ Repite hasta la hora de término
+ Servidor → Ampolleta: 5. Apagar

La sincronía no se guarda: el PC analiza la música o la pantalla, envía solo un color y el servidor descarta lo que llegue tarde. El audio y la imagen nunca salen del PC.

Otros proyectos con ampolletas Tuya reportan entre 12 y 20 cambios por segundo. Alcanza para un ambiente que acompaña, no para un efecto exacto. El modo música debe traer un límite de destellos activado, porque las luces intermitentes pueden afectar a personas fotosensibles.

### Vista de desarrollo

Propongo **Rust en todo el sistema**. Antes la idea era Python primero y Rust después, pero dos requisitos nuevos lo cambian: consumir lo mínimo y tener una app nativa. Con Rust, el servidor es un solo ejecutable sin intérprete ni dependencias, y la app comparte sus tipos de datos. Python queda para la prueba inicial, donde TinyTuya obtiene las claves y confirma que la ampolleta responde.

Para la app propongo **Tauri 2**, que genera un instalador para Windows y un APK para Android desde un mismo código. La interfaz se escribe con HTML y CSS, pero va dentro de la app: no hay página web publicada ni servidor web que mantener. Su soporte móvil es más joven que el de Flutter. Por eso el plan incluye una prueba corta en tu teléfono antes de comprometerse. Si falla, la alternativa es Flutter y el servidor no cambia.

El repositorio tendría tres partes: `servidor`, `app` y `comun`, donde viven los tipos compartidos. La captura de música y pantalla va dentro de la app de Windows. Como estimación, el contenedor puede partir con 1 núcleo, 128 MB de RAM y 2 GB de disco.

## Para después: voz y agentes

Conectar Claude o Gemini queda fuera de esta versión, porque el foco es aprender IoT. El diseño no cierra esa puerta: un agente sería otro cliente de la misma API, igual que la app. Conviene retomarlo cuando los timers funcionen de forma estable.

## Plan

Cada fase deja algo que puedes usar, así que detenerte en cualquiera no bota lo anterior.

| Fase | Resultado | Qué aprendes de IoT | Horas |
| --- | --- | --- | --- |
| 0. Desbloquear | Acceso a Proxmox, claves obtenidas y una ampolleta controlada desde Python | Identidad y clave de un dispositivo, puntos de datos | 4 |
| 1. Probar la base | IOT-Lights funcionando en Windows y sus límites anotados | Conexión única, frecuencia de envío, retraso | 6 |
| 2. Prueba de la app | Un botón en tu teléfono y en Windows, hecho con Tauri | Red local y descubrimiento de equipos | 8 |
| 3. Servidor y timers | Reemplazo de Smart Life en el uso diario | Estado, reconexión y tareas sin supervisión | 20 |
| 4. Acceso externo | Control desde fuera de casa por VPN | Seguridad y exposición de dispositivos | 4 |
| 5. Música | Las luces siguen el audio del PC | Señales, tiempo real y compensación del retraso | 12 |
| 6. Video y juegos | Las luces siguen la pantalla | Reducción de datos antes de enviarlos | 10 |

El total ronda las **64 horas**, con un rango de 48 a 112. Es una estimación gruesa, sin mediciones previas, y excluye el tiempo de aprender Rust desde cero. No requiere comprar equipos ni licencias; el gasto adicional es la electricidad de la laptop.

IOT-Lights es código de terceros, así que revísalo antes de ejecutarlo en la fase 1. Si su sincronía te basta, las fases 5 y 6 se reducen a integrarlo.

## Riesgos y supuestos

| Riesgo | Probabilidad | Impacto | Respuesta |
| --- | --- | --- | --- |
| No se recupera Proxmox | Baja | Alto | Reinstalarlo, después de respaldar lo que tenga |
| Tauri falla en Android | Media | Medio | Probarlo en la fase 2 y cambiar a Flutter |
| La librería de Rust para Tuya no funciona con tu ampolleta | Media | Medio | Probar la alternativa `tuya-rs` o usar TinyTuya detrás del adaptador |
| La clave local cambia | Media | Medio | No desvincular las ampolletas y respaldar las claves |
| La ampolleta aparece conectada pero ignora órdenes | Media | Bajo | Apagarla y encenderla en la pared; detectar el caso en el servidor |
| El alcance crece y pierdes interés | Alta | Alto | Cerrar la fase 3 antes de tocar la sincronía propia |

El plan supone que la laptop puede quedar encendida todo el día y que está en buen estado. Es un equipo antiguo: revisa que la batería no esté hinchada y que ventile bien.

## Observaciones críticas

**Falta definir:** la fecha del objetivo y las horas por semana. Sin eso, el objetivo todavía no es medible en el tiempo.

**Gobierno:** eres patrocinador, director y desarrollador a la vez. Nadie más te va a frenar si el alcance crece, así que el límite de la fase 3 cumple ese papel.

## Complemento: el resto de las luces

Queda fuera del alcance y sirve como referencia. Una luz común se vuelve inteligente de dos maneras. Cambiar la ampolleta permite color y no toca cables, pero deja de responder si alguien apaga el interruptor de pared. Poner un módulo detrás del interruptor conserva la ampolleta común y el uso del interruptor, aunque normalmente solo enciende y apaga.

Muchos módulos necesitan un cable neutro en la caja, que no siempre está. Además, trabajar ahí significa manipular 220 V, con riesgo de electrocución e incendio, así que corresponde a un instalador autorizado por la SEC.

## Fuentes

**Páginas leídas:** [TinyTuya](https://pypi.org/project/tinytuya), [tuya-light](https://github.com/YakupEmreYerli/tuya-light), [IOT-Lights](https://github.com/uncannyRishabh/IOT-Lights), [tuya-music-sync](https://github.com/juhaj77/tuya-music-sync), [ambibulb](https://github.com/dha-aa/ambibulb), [cambio de contraseña en Proxmox](https://pve.proxmox.com/wiki/Root_Password_Reset) y [reemplazo del programa de una ampolleta Tuya](https://ukesharyal.medium.com/de-clouding-a-tuya-smart-bulb-7fafe407bbb8).

**Vistas solo como resultado de búsqueda:** [capas de IoT según la UIT](https://www.itu.int/en/publications/Documents/tsb/2016-InternetOfThings/files/basic-html/page27.html), [puntos de datos de una ampolleta Tuya](https://github.com/rospogrigio/localtuya/wiki/Qualifying-a-device), [Tauri y Flutter](https://tech-insider.org/tauri-vs-flutter-2-13-vs-3-50-rust-webview-or-dart/), [rustuya](https://github.com/tomasgvivo/rustuya), [tuya-rs](https://github.com/skibon02/tuya-rs), [requisitos de Home Assistant](https://shop.zimaspace.com/es/pages/home-assistant-hardware-requirements), [tuya-local](https://github.com/make-all/tuya-local) y [ficha de la Dairu TSTA7014R](https://www.homecenter.com.co/homecenter-co/product/872805/led-wifi-a60-14w-e27-dairu/872805/).

**Sin verificar:** procesador, RAM y versión de Proxmox de la laptop; versión del protocolo de tus ampolletas; y qué canales de color rápido aceptan.

# Aprender IoT con tus ampolletas

Son seis lecciones cortas que van desde la idea general hasta el mensaje que cambia el color de tu luz. Cada una termina con algo que puedes comprobar por tu cuenta.

## 1. IoT es más que sensores

Tu definición de IoT, “sensores que recogen datos”, describe la mitad del ciclo. Un **sensor** convierte algo físico en un dato, como el calor en un número. Un **actuador** hace el camino inverso: convierte un dato en un efecto físico. Entre ambos hay una **decisión**, que puede tomar un programa o una persona.

![Diagram: Tu ampolleta es un actuador: cierra el ciclo (el ciclo de IoT · del mundo físico al dato y de vuelta)](images/chart-8e6aea419b0d070a.png)

+ Mundo físico · Luz, calor, movimiento
+ Sensor · Lo físico pasa a ser dato
+ Decisión · Un programa o tú
+ Actuador (highlighted) · El dato vuelve a ser físico
+ Mundo físico → Sensor
+ Sensor → Decisión
+ Decisión → Actuador
+ Actuador → Mundo físico

Este proyecto usa sobre todo la mitad inferior. No tienes sensores: decides tú, un timer o la música, y la ampolleta actúa. Si algún día agregas un sensor de movimiento, el ciclo se cierra solo y la luz reacciona sin que nadie toque nada.

Lo que distingue a IoT de un control remoto común es que el dispositivo tiene **identidad** en una red. Se le puede hablar por su dirección, preguntar su estado y exigir una clave.

**Compruébalo.** Elige tres aparatos de tu casa y anota si miden, actúan o hacen ambas cosas. Un termostato, por ejemplo, hace las dos.

## 2. Las cuatro capas

La UIT, el organismo de telecomunicaciones de la ONU, separa IoT en cuatro capas. Para ti deberían resultar familiares, porque se parecen a las de una aplicación web.

![Diagram: Cada orden baja cuatro capas hasta volverse luz (capas de IoT · modelo de referencia de la UIT)](images/chart-061599efcbaf8a8c.png)

*The text below describes the image above and may be incomplete or inexact.*

+ Capa · En este proyecto · En una app web
+ Aplicación · App en Android y Windows · Frontend
+ Servicio · Programa en la laptop · Backend
+ Red · WiFi, router y protocolo de Tuya · HTTP y puertos
+ Dispositivo (highlighted) · Las ampolletas Dairu · API de un tercero
+ Aplicación → Servicio
+ Servicio → Red
+ Red → Dispositivo

La diferencia importante está abajo. En la web, si la API de un tercero falla, reintentas y sigues. En IoT, el “tercero” es un objeto que puede quedarse sin corriente, perder la señal o estar ocupado con otro cliente. Por eso el servidor debe asumir que la ampolleta desaparecerá en cualquier momento y saber reconectarse.

Separar capas también te protege de los cambios. Puedes reemplazar la app sin tocar el servidor, o agregar otra marca de luces sin tocar la app.

**Compruébalo.** Abre Smart Life y piensa qué hay en cada capa cuando la usas. La capa de servicio, en ese caso, está en los servidores de Tuya. Este proyecto la trae a tu casa.

## 3. Dentro de la ampolleta

Un **LED** es un material que emite luz cuando lo atraviesa corriente. El color depende del material, así que un LED rojo siempre es rojo. Para lograr otros colores, la ampolleta trae varios grupos y mezcla su luz.

![Diagram: El chip decide cuánta energía llega a cada color (dentro de la ampolleta · esquema simplificado)](images/chart-ac20b4af4496ad0f.png)

+ Red eléctrica · 220 V alternos
+ Fuente interna · Entrega corriente continua
+ Router · Trae la orden por WiFi
+ Chip con WiFi · Descifra la orden y define el brillo de cada grupo
+ Grupos de LED (highlighted) · Rojo, verde y azul · Blanco cálido y blanco frío
+ Red eléctrica → Fuente interna
+ Fuente interna → Grupos de LED: energía
+ Fuente interna → Chip con WiFi: alimenta
+ Router → Chip con WiFi
+ Chip con WiFi → Grupos de LED: control

Queda una pregunta: cómo se logra un rojo tenue. En vez de bajar la corriente, lo habitual es encender y apagar el LED muy rápido. Tu ojo no alcanza a ver los cortes y percibe el promedio. Eso se llama **modulación por ancho de pulso**, o PWM.

![Diagram: Más tiempo encendido se percibe como más brillo (modulación por ancho de pulso · tres niveles de brillo)](images/chart-43334fc4940ededd.png)

*The text below describes the image above and may be incomplete or inexact.*

+ 25 % encendido · Se ve tenue
+ 50 % encendido · Se ve intermedio
+ 75 % encendido · Se ve brillante
+ el tiempo avanza hacia la derecha

Con esas dos ideas ya puedes explicar cualquier color. Morado es rojo y azul encendidos a la vez. Morado tenue es lo mismo, con pulsos más cortos.

**Compruébalo.** Pon la ampolleta en un brillo bajo y grábala con el teléfono en cámara lenta. Si aparece un parpadeo o unas franjas, estás viendo los pulsos. Si no aparece, puede que la frecuencia sea demasiado alta para tu cámara. No abras la ampolleta: por dentro trabaja con 220 V.

## 4. La red de tu casa

Piensa en la red como un edificio. El **router** es la conserjería, por donde pasa toda la correspondencia. La **dirección IP** es el número de departamento de cada equipo, como `192.168.1.50`. El **puerto** es la persona dentro del departamento: un mismo equipo puede tener varios programas escuchando, cada uno en su número.

El router suele repartir las direcciones de forma automática, con un servicio llamado **DHCP**, y pueden cambiar. Para un servidor eso es un problema, porque la app no sabría dónde encontrarlo. La solución es reservar en el router una dirección fija para la laptop y las ampolletas.

Hay dos formas de enviar mensajes. **TCP** es como una llamada: se establece una conexión y se confirma que todo llegó. **UDP** es como gritar en el pasillo: es rápido y nadie confirma. Tus ampolletas usan ambas. Con UDP anuncian que existen, y con TCP reciben órdenes en el puerto 6668.

Esa llamada TCP explica una limitación central del proyecto: la ampolleta atiende **una llamada a la vez**. Si Smart Life la tiene ocupada en la red local, tu programa no puede entrar.

**Compruébalo.** Busca la IP de una ampolleta en la lista de equipos del router y ejecuta esto en PowerShell, con tu número. Si `TcpTestSucceeded` dice `True`, la ampolleta está escuchando.

```
Test-NetConnection 192.168.1.50 -Port 6668
```

## 5. El viaje de una orden

Para cambiar un color, tu programa no envía la palabra “rojo”. Envía valores a casillas numeradas que Tuya llama **puntos de datos**, o DP. Piensa en un objeto con campos, donde las claves son números.

![Diagram: Una orden viaja cifrada y llega como números (el viaje de una orden · de la app a la luz)](images/chart-32bba6be8908466b.png)

+ 1\. Orden · Rojo al 100 %
+ 2\. Puntos de datos · 21 = colour · 24 = 016803e803e8
+ 3\. Cifrado · Con la clave local
+ 4\. Red local · TCP, puerto 6668
+ 5\. Chip · Descifra y ajusta los pulsos
+ 6\. Luz (highlighted) · Solo brilla el grupo rojo
+ 1\. Orden → 2. Puntos de datos
+ 2\. Puntos de datos → 3. Cifrado
+ 3\. Cifrado → 4. Red local
+ 4\. Red local → 5. Chip
+ 5\. Chip → 6. Luz

Estas son las casillas habituales en ampolletas de color recientes. Las tuyas se confirman en la fase 0.

| DP | Qué guarda | Valores |
| --- | --- | --- |
| 20 | Encendida o apagada | verdadero o falso |
| 21 | Modo | white, colour, scene, music |
| 22 | Brillo del blanco | 10 a 1000 |
| 23 | Temperatura del blanco | 0 a 1000 |
| 24 | Color | tono, saturación y brillo en hexadecimal |
| 27 y 28 | Color rápido para sincronía | lo usan los proyectos de música |

El valor `016803e803e8` parece un secreto, pero son tres números pegados. `0168` es 360, el tono en grados. `03e8` es 1000, la saturación al máximo. El último `03e8` es el brillo al máximo. Tono 360 es rojo, así que el mensaje dice “rojo puro a tope”.

Antes de salir, todo se cifra con la **clave local**. Sin ella, cualquiera conectado a tu WiFi podría manejar tus luces. Por eso conviene tratarla como una contraseña.

**Compruébalo.** El verde está en el tono 120, que en hexadecimal es `0078`. ¿Qué mensaje enviarías para un verde a medio brillo? La respuesta es `007803e801f4`, porque 500 es `01f4`.

En la fase 0 puedes verlo en vivo con este programa. Los tres datos salen del asistente de TinyTuya, y la versión puede ser otra.

```
import tinytuya

luz = tinytuya.BulbDevice("ID", "192.168.1.50", "CLAVE_LOCAL")
luz.set_version(3.3)

print(luz.status())        # muestra tus puntos de datos
luz.turn_on()
luz.set_colour(255, 0, 0)  # rojo
```

## 6. Cómo elegir tecnología en IoT

En software casi nunca eliges el medio de transporte. En IoT es una de las primeras decisiones, porque define batería, alcance y equipos adicionales.

| Red | Conviene cuando | Costo principal |
| --- | --- | --- |
| WiFi | El aparato está enchufado y ya tienes router | Gasta más energía |
| Zigbee | Hay muchos aparatos o usan pilas | Necesita un receptor propio |
| Bluetooth | El teléfono está cerca | Corto alcance |
| LoRa | Hay kilómetros de distancia, como en un campo | Solo mensajes muy pequeños |

Sobre la red viaja un protocolo, que es el idioma. **MQTT** es muy usado en IoT: funciona como una cola de mensajes a la que varios se suscriben. **Matter** es un estándar más nuevo que busca que cualquier marca funcione con cualquier app. Aquí usamos el protocolo de Tuya porque es el que hablan tus ampolletas. MQTT agregaría un servicio más sin resolver ningún problema.

Antes de comprar o programar, cinco preguntas evitan la mayoría de los errores:

1. **¿Qué pasa si se cae internet?** Aquí, la app en casa y los timers siguen funcionando.
2. **¿Quién guarda las claves?** Tú, después de obtenerlas una vez.
3. **¿Qué hace el aparato cuando vuelve la luz?** Hay que probarlo.
4. **¿Qué ocurre si el fabricante cierra?** El control local debería seguir mientras no vuelvas a vincular las ampolletas.
5. **¿Qué daño puede causar si falla?** Con una luz, poco. Con una estufa o una cerradura, la respuesta cambia todo el diseño.

**Compruébalo.** Responde las cinco para un sensor de humedad en un invernadero sin WiFi. Notarás que la red y la energía cambian por completo.

## Para seguir aprendiendo

Vi estas páginas como resultado de búsqueda, sin recorrerlas completas. Están en el orden en que las usaría.

- [IoT para principiantes, de Microsoft](https://github.com/microsoft/IoT-For-Beginners): 24 lecciones gratuitas, con traducción al español. Permite simular sensores y actuadores sin comprar equipos. Complementa las lecciones 1 y 2.
- [Modulación por ancho de pulso, de SunFounder](https://docs.sunfounder.com/projects/vincent-kit/es/latest/arduino/1.3_analog_write.html): el mismo principio de la lección 3, aplicado a un LED con Arduino.
- [Qué es el Protocolo de Internet, de Cloudflare](https://www.cloudflare.com/es-la/learning/network-layer/internet-protocol/): direcciones IP, TCP y UDP en español. Profundiza la lección 4.
- [Puntos de datos de Tuya, de LocalTuya](https://github.com/rospogrigio/localtuya/wiki/Qualifying-a-device): de aquí sale el ejemplo de color de la lección 5. Está en inglés.
- [Introducción al Internet de las Cosas, en edX](https://edx.org/es/course/introduccion-al-internet-de-las-cosas): curso en español de cinco semanas, si quieres algo más formal.

# Casos base

Tres proyectos abiertos ya controlan ampolletas Tuya desde la red local. Este proyecto parte de sus decisiones y agrega lo que les falta: timers en un servidor siempre encendido y una app nativa.

## Comparación

|  | IOT-Lights | tuya-light | tuya-music-sync |
| --- | --- | --- | --- |
| Lenguaje | Rust | Python | Python |
| Sistema | Windows, Linux y macOS | Linux | Windows |
| Para qué sirve | Seguir música y pantalla | Control diario y escenas | Seguir música |
| Desde el teléfono | Panel web en la red | Página web emparejada | No documentado |
| Timers | No documentados | No documentados | No documentados |
| Licencia | MIT o Apache 2.0, según su insignia | GPL 2.0 o posterior | MIT |
| Rol aquí | Base de la sincronía | Base del servidor | Referencia para medir |

Los datos salen de la documentación de cada proyecto, no de pruebas propias. La licencia importa si reutilizas código: MIT y Apache lo permiten conservando los avisos. GPL exige publicar tu código con la misma licencia si distribuyes el programa.

## IOT-Lights: la base de la sincronía

[IOT-Lights](https://github.com/uncannyRishabh/IOT-Lights) resuelve el problema más difícil del proyecto: convertir música o imagen en luz, a tiempo.

![Diagram: Todo se resume a un color antes de salir a la red (IOT-Lights · recorrido de la señal)](images/chart-5e681e6e6ba39604.png)

+ Audio del PC · Un bloque cada 11,6 ms
+ Análisis · Separa voz e instrumentos
+ Pantalla · Se reduce a 64 × 36
+ Color dominante · Ignora las barras negras
+ Coreógrafo (highlighted) · Elige el cambio y limita cuántos se envían
+ Conexión permanente · Punto de datos 27
+ Ampolletas Tuya · 15 a 20 cambios por segundo
+ Audio del PC → Análisis
+ Pantalla → Color dominante
+ Análisis → Coreógrafo
+ Color dominante → Coreógrafo
+ Coreógrafo → Conexión permanente
+ Conexión permanente → Ampolletas Tuya

La idea que lo sostiene es **reducir los datos lo antes posible**. Una pantalla tiene millones de píxeles, pero la ampolleta solo puede mostrar un color. Por eso achica cada cuadro a 64 × 36 puntos antes de analizarlo. Con el audio hace algo parecido: trabaja en bloques de unas 512 muestras y obtiene cuánta energía hay en cada parte del sonido.

El **coreógrafo** decide si el cambio debe ser suave o inmediato. También frena los envíos, porque el chip de la ampolleta es lento y se satura. Si se juntan varias órdenes, las fusiona y manda solo la más reciente.

Usa el punto de datos 27 en vez del 24. Según su autor, el canal normal agrega una transición de 300 a 500 ms, que arruina el ritmo.

**Límites.** Solo lista dos modelos probados: una Wipro y una genérica de 14 W. Su documentación trae un script de inicio para Linux y macOS, sin equivalente para Windows, así que ahí se compila y se ejecuta directo. Tampoco describe qué hace si se corta la conexión.

**Cómo probarlo en la fase 1.** Con Rust instalado y tus datos de la fase 0, se compila con `cargo build --release`. Luego se puede encender una luz con la orden `control` y probar la pantalla con `imax`.

## tuya-light: la base del servidor

[tuya-light](https://github.com/YakupEmreYerli/tuya-light) controla ampolletas desde un panel de escritorio, la terminal y una página para el teléfono. Lo valioso está en cómo mantiene la relación con cada luz.

Deja un programa siempre corriendo, que en Linux se llama **daemon**. Ese programa mantiene abierta la conexión con cada ampolleta y le envía un **latido**, un mensaje mínimo que evita que la cierre. Así, leer el estado tarda decenas de milisegundos, sin tener que conectarse cada vez.

También resuelve bien el control deslizante. Al arrastrar el brillo se generan decenas de órdenes, pero mientras una se ejecuta, la nueva reemplaza a la pendiente. La luz llega al valor final sin quedarse atrás.

En seguridad, guarda las claves en un archivo que solo tu usuario puede leer y nunca las envía al teléfono. El teléfono se empareja una vez y recibe su propio permiso, que se puede revocar.

**Límites.** Está pensado para Linux. Su licencia GPL hace que convenga estudiar el diseño y escribir código propio.

## tuya-music-sync: la referencia para medir

[tuya-music-sync](https://github.com/juhaj77/tuya-music-sync) sincroniza música en Windows y está muy bien dividido en módulos: captura, análisis, color, efectos y lámparas. Sirve para entender el problema aunque no uses su código.

Su lección principal es que hay **tres ritmos distintos**. Analiza el audio 60 veces por segundo, calcula el color 30 veces y envía hasta 20 órdenes a cada lámpara. Cada etapa va a la velocidad que necesita, y la más lenta manda.

La segunda lección es cómo tratar el **retraso**. Entre la WiFi y la ampolleta calcula de 100 a 150 ms. Como no puede eliminarlo, estima el pulso de la canción y envía la orden un poco antes, para que la luz cambie justo con el golpe.

Para detectar ese golpe mira la energía entre 40 y 200 Hz, donde suele estar el bombo. Además usa el punto de datos 28, que cambia el color de inmediato, mientras que el 24 tarda unos 0,7 segundos en fundirse.

**Límites.** Su autor solo probó un modelo, de marca Airam. También documenta una falla útil de conocer: la lámpara aparece conectada pero ignora órdenes, y se arregla apagándola en la pared.

## Qué tomamos de cada uno

| Decisión | Viene de | Dónde se usa |
| --- | --- | --- |
| Reducir imagen y audio en el PC, y enviar solo un color | IOT-Lights | Sincronía |
| Canal rápido de color, con el normal como respaldo | IOT-Lights y tuya-music-sync | Adaptador |
| Conexión permanente con latido | tuya-light | Adaptador |
| La orden nueva reemplaza a la pendiente | tuya-light e IOT-Lights | Árbitro |
| Claves solo en el servidor | tuya-light | Servidor |
| Adelantar la orden para compensar el retraso | tuya-music-sync | Sincronía |
| Reintentar cada vez más espaciado si una luz no responde | tuya-music-sync | Adaptador |

Los dos proyectos de sincronía no coinciden en el canal rápido: uno usa el 27 y el otro el 28. Tampoco en cuánto demora el normal. Es probable que dependa del modelo, así que en la fase 1 se prueban ambos en tu Dairu.

## Por qué no Home Assistant

[Home Assistant](https://www.home-assistant.io) es la solución establecida para casas completas y tiene una integración local para Tuya. Para este proyecto tiene dos problemas. Su guía para máquinas virtuales parte en 2 GB de RAM, mucho para una laptop antigua y dos luces. Además, resuelve por ti justo lo que quieres aprender. Queda como plan B si solo te interesara el resultado.

# Glosario

Cada palabra viene con una explicación corta y con el lugar donde aparece en este proyecto.

## Dispositivos y luz

| Palabra | Qué significa | Dónde aparece aquí |
| --- | --- | --- |
| Actuador | Aparato que convierte un dato en un efecto físico | La ampolleta |
| Firmware | Programa que vive dentro de un aparato | El que Tuya puso en la ampolleta |
| LED | Componente que emite luz cuando pasa corriente | Los grupos de color |
| Microcontrolador | Computador diminuto de un solo chip | Recibe órdenes y maneja los LED |
| PWM | Encender y apagar muy rápido para simular intensidad | El control del brillo |
| Sensor | Aparato que convierte algo físico en un dato | No hay en esta versión |
| Temperatura de color | Qué tan cálido o frío es un blanco, en kelvin | Tu ampolleta va de 2700 K a 6500 K |
| Tono, saturación y brillo | Forma de describir un color con tres números | Punto de datos 24 |

## Redes

| Palabra | Qué significa | Dónde aparece aquí |
| --- | --- | --- |
| Dirección IP | Número que identifica a un equipo en la red | Cómo se encuentra cada ampolleta |
| DHCP | Servicio que reparte direcciones IP | Lo hace tu router |
| Latencia | Tiempo entre enviar una orden y ver su efecto | El desafío de la sincronía |
| Latido | Mensaje mínimo que mantiene viva una conexión | Servidor y ampolletas |
| Puerto | Número que identifica a un programa dentro de un equipo | El 6668 de la ampolleta |
| Red local | Los equipos conectados a tu router | Por donde viajan las órdenes |
| TCP | Conexión que confirma la entrega | Las órdenes |
| UDP | Envío rápido sin confirmación | El anuncio de las ampolletas |
| VPN | Túnel cifrado hacia una red privada | Usar la app fuera de casa |

## Tuya

| Palabra | Qué significa | Dónde aparece aquí |
| --- | --- | --- |
| Clave local | Contraseña propia de cada dispositivo para cifrar mensajes | Se obtiene en la fase 0 |
| Punto de datos (DP) | Casilla numerada con una propiedad del dispositivo | 20 enciende, 24 da color |
| Smart Life | App de Tuya para vincular y controlar dispositivos | Lo que usas hoy |
| TinyTuya | Librería de Python que habla con dispositivos Tuya | La prueba de la fase 0 |
| Vincular | Asociar el dispositivo a una cuenta y a tu WiFi | Hacerlo de nuevo cambia la clave |

## Software e infraestructura

| Palabra | Qué significa | Dónde aparece aquí |
| --- | --- | --- |
| Adaptador | Pieza que traduce entre tu sistema y uno externo | Entre el servidor y Tuya |
| API | Puerta por la que un programa recibe órdenes de otro | Entre la app y el servidor |
| Arquitectura 4+1 | Forma de describir un sistema con cuatro vistas y escenarios | La estructura del diseño |
| Contenedor | Espacio aislado y liviano para correr un programa | Donde vive el servidor |
| Daemon | Programa que corre siempre en segundo plano | El servidor |
| Proxmox | Sistema que divide un equipo en varios aislados | Lo que corre en la laptop |
| Tauri | Herramienta para hacer apps nativas con interfaz web y Rust | La app |
