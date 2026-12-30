import type { ErrorCode } from "./transport";

export const errorText: Record<ErrorCode, string> = {
  bad_request:
    "El servidor no entendió la orden. Actualiza la app y el servidor a la misma versión.",
  unauthorized: "El servidor rechazó el token. Revisa que sea el mismo que usa el servidor.",
  light_not_found:
    "El servidor ya no tiene esta ampolleta. Revisa la lista de luces en el servidor.",
  light_auth_failed:
    "La ampolleta rechaza la clave local o la versión. Vuelve a importar las claves en el servidor.",
  light_offline: "La ampolleta no responde. Revisa que el interruptor de la pared esté encendido.",
  not_confirmed: "La ampolleta no confirmó el cambio. Mira si cambió y vuelve a intentarlo.",
  invalid_name: "Escribe un nombre de 1 a 32 caracteres, sin caracteres de control.",
  unsupported: "Esta ampolleta no admite ese ajuste.",
  timer_not_found: "Ese timer ya no existe. La lista se actualizará en unos segundos.",
  too_many_timers: "Hay demasiados timers. Elimina alguno antes de crear otro.",
  internal: "El servidor tuvo un error interno. Reinícialo y vuelve a intentarlo.",
  not_configured: "Falta la conexión. Escribe la dirección y el token del servidor.",
  invalid_address: "La dirección no es válida. Escríbela así: http://192.168.1.10:7420",
  server_unreachable:
    "No se encuentra el servidor. Revisa que esté encendido y que uses la misma red wifi.",
  timeout: "El servidor tardó demasiado en responder. Revisa el wifi y vuelve a intentarlo.",
  storage:
    "No se pudo leer o guardar la conexión en este dispositivo. Reinicia la app y vuelve a intentarlo.",
  invalid_qr: "Ese código no es de ToroLights. Muéstralo con torolights-server pair.",
  scanner_unavailable:
    "No se pudo abrir el escáner. Revisa que tengas internet y vuelve a intentarlo, o escribe los datos.",
};
