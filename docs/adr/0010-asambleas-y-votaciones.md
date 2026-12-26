# ADR 0010 · Asambleas y votaciones

- **Estado:** aceptada
- **Fecha:** 2026-11-08
- **Reemplaza:** el invariante 4 de AGENTS.md §9 («secreto del voto») y el esquema de votación
  inicial (`inscripciones`, un bien = una persona).

## Contexto
El plan 06 cubre el ciclo completo de la asamblea general de propietarios (Ley 675 de 2001,
arts. 37–49): convocatoria, registro y poderes, quórum, orden del día, votaciones ponderadas por
coeficiente (presencial, web y WhatsApp), elecciones, consulta por escrito y acta. La práctica
de las PH (versión usada en 2026, `dad_phback`) mostró que el registro en la puerta es el cuello
de botella, que una persona representa varios bienes y que la plataforma maneja varias
asambleas a la vez con las mismas líneas de WhatsApp.

## Decisión
**Modelo de votante**
- **Padrón** por reunión: foto de los bienes activos con el coeficiente del cuadro vigente y su
  representante, tomada al convocar. Los coeficientes no cambian con una reunión instalada.
- **Asistente** = la persona presente con sus medios (teléfono, línea de WhatsApp, rótulo,
  papeleta) y los bienes que representa (`asistente_bienes`, un bien en un solo asistente a la
  vez; propios o por poder). **Un voto del asistente = una participación por cada bien**, en una
  transacción; no hay voto diferenciado por bien.
- La **asistencia la certifica la mesa** al firmar: cuenta para el quórum de inmediato. Salidas
  con hora y motivo (`asistente_presencias`) y reingresos; quien sale deja de votar.
- Las preguntas se votan con los bienes **habilitados** al abrirlas (presentes y sin
  restricción por mora), más los que ingresan mientras siguen abiertas
  (`pregunta_habilitados`): es la base de la decisión y el trigger la exige.
- **Morosos**: listado que entrega la PH por asamblea (sin depender de contabilidad), con
  efecto `informativo`, `sin_voto` o `sin_voto_ni_quorum`. **Validar con asesor** (la
  jurisprudencia limita restringir el voto del moroso); la elección queda auditada y en el acta.
- **Poderes**: máximo de bienes por apoderado, cargos que no pueden ser apoderados y soporte
  obligatorio son configuración de cada asamblea; la verificación puede quedar pendiente.

**Visibilidad del voto (cambia el invariante 4)**
- No existe el secreto absoluto en la práctica de las PH: se elimina `secreto`. Quedan
  `nominal` (el detalle va en el acta) y `reservado` (el vínculo bien → opción se guarda; el
  detalle solo con `asambleas.votos.ver_detalle` y cada consulta se audita). `VotoId` sigue en
  UUID v4: la hora ya está en la participación y no hay motivo para cambiarlo.
- La auditoría y las confirmaciones nunca llevan la opción elegida.

**Cómputo**
- Cada pregunta declara su base (`coeficiente`, por defecto, o `unidades`); el escrutinio
  calcula ambas y decide una; por unidades se advierte en el acta (art. 49).
- Reglas: simple (más de la mitad de lo habilitado, art. 45), calificada 70 % del total
  (art. 46) o personalizada (porcentaje sobre presentes o total, según el reglamento).
- Tipos: sí/no (la abstención se calcula; ver «Cambios»), selección única, selección múltiple (cada opción se
  decide por separado) y **elección por cociente electoral** con residuos mayores (votos en
  blanco cuentan para el cociente; un empate en el último cupo queda marcado). Las elecciones
  de consejo, revisor fiscal y comité crean las asignaciones de rol (origen `asamblea`) cuando
  el conductor las aplica.
- Quórum: más de la mitad en primera convocatoria; en segunda y por derecho propio, número
  plural (al menos dos bienes). Segunda convocatoria: tercer día hábil siguiente a las 8:00
  p. m. (art. 41); derecho propio: primer día hábil del cuarto mes tras el periodo (art. 39).
  Antelación de 15 días calendario en ordinarias de primera convocatoria: **informativa** desde
  el 2026-12-16 (ver «Cambios»).
- Fotos del quórum en la instalación y al abrir y cerrar cada pregunta (acta e impugnación).

**Canales**
- **Registro asistido en la mesa** (≤ 20 s por asistente): busca por código o documento,
  agrega con un toque los otros bienes y los poderes, entrega un **rótulo genérico Code 128**
  (paquetes preimpresos, hoja en PDF) y envía la plantilla `confirmar_asistencia` con un botón
  «Confirmar» que abre la ventana de 24 h de Meta. La mesa ve si la plantilla falló (acuses
  `statuses`) para entregar el rótulo.
- **WhatsApp**: cada botón o fila lleva `vt:{tenant}:{pregunta}:{opcion}:{asistente}`: dos
  asambleas simultáneas nunca mezclan votos, ni dos asistentes que comparten teléfono (ver
  «Cambios», 2026-12-24). El texto libre solo vota con una única pregunta pendiente.
- El celular que digita la mesa queda solo en el asistente de esa asamblea; no se guarda en el
  censo (un apoderado puede ser alguien que no vuelve: su número no sirve para otra cosa).
- **Puestos de escaneo** (rótulo → opción) y **voto asistido** por operador: exigen
  `asambleas.votos.registrar`; clave de idempotencia por lectura (la consola reintenta tras un
  corte). Sin servidor local en el salón: internet con módem 4G de respaldo.
- **Papeleta virtual** (enlace personal, token como hash): ingreso en reuniones virtuales o
  mixtas, voto web y salida. El video va en un proveedor externo (Google Meet).
- **Consulta por escrito** (art. 43): al convocar se habilita a cada representante y las
  preguntas quedan abiertas hasta el plazo (máximo un mes); el worker cierra al vencer.

**Líneas de WhatsApp**
- Cualquier línea atiende cualquier PH. Más líneas suman rendimiento (80 mps cada una),
  resiliencia (calidad propia) y franquicia de mensajes de servicio gratuitos (1 000 al mes por
  número desde el 1-oct-2026); no suben el límite de clientes por día (es del portafolio).
- Una sola app de Meta suscrita a la cuenta de WhatsApp Business (WABA) recibe los webhooks de
  todos sus números (cada uno llega con su `phone_number_id`) y envía por cualquiera con el
  mismo token: basta un `WHATSAPP_ACCESS_TOKEN` (usuario del sistema) mientras todas las líneas
  estén en la misma WABA. El portafolio empieza con 2 números y sube a 20 al verificar el
  negocio (confirmar en la cuenta).
- La conversación iniciada por la plataforma (plantillas de asambleas y avisos de tickets) sale
  por la línea activa con más **franquicia de servicio** libre este mes; las plantillas se
  pagan aparte y no la consumen (`elegir_linea_whatsapp`). Queda fija en el asistente; si
  escribe por otra, se le responde por esa. `phone_number_quality_update` degrada la línea.
- Costo por asamblea: los mensajes de la reunión se marcan en el outbox (`reunion_id`) y se
  valorizan con `tarifas_whatsapp` (editable por la plataforma; el valor exacto sale de la
  factura de Meta). Se cobra dentro del valor de la asamblea.

**Tiempo real y acta**
- Tablero en vivo por WebSocket: cada cambio hace `pg_notify` en su transacción; la API escucha
  (`LISTEN`) y recalcula desde la BD a lo sumo cada ~500 ms por reunión con pantallas
  conectadas. Sin Redis (se retira de la infraestructura).
- Acta en PDF con **Typst como librería** (`infra-pdf`), plantilla versionada y datos ya
  calculados; fuentes embebidas. Sin firma electrónica: se sube el escaneo firmado, la comisión
  la aprueba y se publica (libro de actas).

## Consecuencias
- El esquema de votación inicial se reemplaza con una migración reversible (no tenía datos
  reales); `participaciones` pierde `UNIQUE (wamid)` (un voto cubre varios bienes).
- Nuevos permisos `asambleas.registrar`, `asambleas.votos.registrar` y
  `plataforma.whatsapp.gestionar`, y el rol plantilla `operador_asamblea`.
- Las plantillas `confirmar_asistencia` y `convocatoria_asamblea` deben aprobarse en Meta.
- Typst arrastra avisos RustSec transitivos (crates sin mantenimiento y DoS de `quick-xml`, que
  solo se alcanza si una plantilla analiza XML): quedan como excepciones documentadas en
  `deny.toml` (aprobado el 2026-11-08) y se revisan al actualizar Typst.
- Pendiente para una fase posterior: tarjetas de respuesta por imagen (tipo Plickers), prueba de
  carga con un simulador externo y la cola local de la consola de mesa (lado front).

## Cambios

**2026-12-16: la antelación legal deja de bloquear.** El servicio se contrata a veces horas antes
de la asamblea, así que el sistema convoca con cualquier fecha que no haya pasado y deja en la
auditoría `dias_antelacion` y `antelacion_legal`; la interfaz solo muestra una nota discreta de
referencia (la convocatoria ya la hizo el cliente). Se agregan el reenvío de la
convocatoria a los representantes del padrón y la planilla de firmas en PDF (con las casillas de
autorización de envío de información, que se recogen en papel), y la plataforma puede listar las
asambleas de todos los clientes (`asambleas_plataforma`, `SECURITY DEFINER`, solo lectura) para
hacerles seguimiento; la gestión sigue ocurriendo dentro de cada copropiedad.

**2026-12-17: el orden del día de la ordinaria se carga solo.** Casi todas las ordinarias siguen
el mismo orden del día, así que `crear_reunion` carga los 15 puntos habituales
(`domain::reunion::orden_del_dia_ordinaria`) en la misma transacción. Los años salen de la fecha de
la asamblea en la zona de la copropiedad (estados financieros del año anterior, presupuesto del año
de la reunión). No aplica a la extraordinaria ni a la consulta por escrito. Sigue siendo editable en
borrador (agregar, quitar, reordenar). El plazo para entregar proposiciones lo fija cada
convocatoria, por eso el texto no trae una fecha.

**2026-12-17: prueba de recibido del correo y códigos de bienes en las constancias.** El correo
no tiene acuse de lectura (y un píxel de seguimiento es poco fiable y sensible bajo la Ley 1581),
así que cada correo de convocatoria lleva un enlace personal (`recibos_convocatoria`, solo el hash
del token, un enlace por correo; `WEB_URL_PUBLICA` arma la dirección). Abrirlo (`GET`) no confirma,
porque los escáneres de correo abren los enlaces; el botón (`POST`, idempotente, conserva la primera
fecha) sí. La constancia del correo trae `recibido_en` y todas traen `codigos_bienes` (los bienes
que representa la persona). Los códigos de bienes se ordenan en orden natural (`clave_natural`)
en todos los listados.

**2026-12-17: código de registro por bien y autorregistro de remotos.** En una asamblea virtual o
mixta la persona se registra sola, sin QR ni WhatsApp de por medio: al convocar se genera un código
de 4 dígitos por bien y asamblea (5 desde 10 000 bienes; el mismo número puede repetirse entre
asambleas y copropiedades, solo importa el par asamblea-bien). Llega con el correo de la
convocatoria junto con el enlace de registro, y la hoja de códigos en PDF cubre a quien no tiene
correo. En la página pública escribe inmueble, código, nombre, documento y celular o correo, y
queda **pendiente**: la mesa lo compara con el representante del padrón y lo aprueba o rechaza, y
ningún mensaje sale hasta que la mesa valide y la asamblea tenga el registro abierto (al abrirlo
salen los diferidos). Tres fallos con el código de un bien lo bloquean 15 minutos; los intentos se
guardan aunque la petición termine en error, y el error no revela si falló el inmueble o el código.
El código se guarda en claro: es un PIN corto de una sola asamblea, cifrarlo con una llave maestra
no aportaría protección real y la defensa es el bloqueo, el límite por IP, el aislamiento por RLS y
la validación humana. Riesgo conocido: el bloqueo es por bien, así que un ataque repartido entre
muchos bienes depende del límite por IP y de la validación de la mesa. Presencial y mixta en sala
no usan código: la mesa captura el celular mientras la persona firma y se le envía la plantilla
de confirmación.

**2026-12-17: cierre del registro y asistentes tardíos.** Quien preside puede ordenar el cierre del
registro (`cerrar_registro`; `reabrir_registro` lo revierte), con `asambleas.conducir`. No es un
estado nuevo de la reunión sino una marca (`registro_cerrado_en/por`) que solo vale con el registro
abierto: así no se toca la máquina de estados ni lo que ya depende de ella. Cerrado, ninguna vía
suma gente nueva al quórum (mesa, prerregistro, aprobación de un autorregistro, poder nuevo o
papeleta de quien nunca estuvo presente) y todas responden 409. Quien llega tarde entra con
`autorizar_tardio` y el permiso `asambleas.conducir`: el registro se abre **un momento solo para esa
persona**, en la misma transacción, sin reabrirlo para los demás, y el asistente queda marcado
`tardio_en` con la cuenta que lo aprobó (su nombre se resuelve con una función `SECURITY DEFINER`
porque las cuentas son de otro ámbito) y auditado como `asambleas.registro.tardio`. Quien ya había
estado presente y se retiró vuelve sin autorización.

**2026-12-23: la autorización de tardío no suma bienes.** Con el registro cerrado, a quien ya es
asistente no se le agregan bienes (propios ni con poder), ni siquiera con `autorizar_tardio`: sería
seguir recibiendo registros. La autorización es solo para personas nuevas o para el ingreso de quien
nunca estuvo presente; para sumar bienes se reabre el registro.

**2026-12-23: la mesa no autoriza, registra quién autorizó.** La mesa la opera normalmente un tercero
contratado, así que atribuir a su cuenta la reapertura del registro o un ingreso tardío era falso.
Ambas operaciones exigen ahora escribir quién autoriza (nombre y cargo) y admiten un comentario;
`autorizar_tardio` (sí/no) pasa a ser `autorizacion_tardio`. Se guardan en `autorizaciones_registro`,
historial de solo inserción, con la cuenta que operó aparte. El nombre es texto libre a propósito:
quien preside puede no tener cuenta ni estar en el censo. Es un dato personal, por eso la auditoría
solo guarda el id de la autorización. El acta las lista en orden cronológico, bajo la asistencia; los
tardíos anteriores a este cambio no aparecen ahí, porque no consta quién los autorizó.

**2026-12-23: la abstención se calcula, no se vota.** Era una opción más de las preguntas sí/no y
quedaba en cero aunque hubiera asistentes sin votar. Ahora es lo habilitado menos lo que votó por
alguna opción (`Escrutinio::con_abstencion_calculada`), en todos los tipos de pregunta, y queda fija
al cerrar. No cambia ninguna decisión: la mayoría ya se medía sobre los habilitados. Los resultados
guardados antes la calculan al leerse; si alguien votó «Abstención» como opción, se suma ahí.

**2026-12-17: videos internos en la proyección.** Mientras la gente se registra, la pantalla de la
sala repite en bucle videos cortos de la entidad (bienvenida, cómo votar). Son propios: un archivo
MP4 o WebM guardado en el almacén (`videos_reunion.archivo_id`) o una URL `http(s)` definida
(`videos_reunion.url`, exactamente una de las dos por `CHECK`); no se incrustan servicios de
terceros, que rastrean a quien mira y se caen sin aviso. Los videos solo entran por su propio
camino de validación (`TipoArchivo::validar_video`, por contenido, hasta 24 MB) para que el camino
general de documentos y fotos no los admita. La lista admite hasta cinco y se prepara con
`asambleas.convocar`; el enlace firmado de una hora lo entrega la lista a quien tiene
`asambleas.ver`, y la pantalla descarga el archivo completo y lo repite desde la memoria (no
hace falta `Range`). Quitar un video no borra el archivo del almacén.

**2026-12-17: remitente de los correos y ritmo.** La dirección que firma todo correo es la de la
plataforma (`SMTP_REMITENTE`, con SPF/DKIM/DMARC); usar la de cada copropiedad sin su DNS lo
haría fallar la autenticación. Lo que cambia por entidad es el nombre visible y el «Responder a»
(`entidades.nombre` y `entidades.correo`, resueltos al despachar en `outbox_reclamar`; la entidad
de la plataforma y los mensajes sin entidad salen con el nombre por defecto). El gateway limita
el ritmo con `SMTP_MAX_POR_MINUTO` (20 por omisión) para no dañar la reputación de la IP con una
ráfaga: las convocatorias grandes tardan más, pero el outbox conserva lo pendiente.

**2026-12-24: el botón de voto lleva el asistente.** Un mismo celular puede estar en varios
asistentes de una reunión (una familia, un apoderado registrado aparte). El id del botón no decía
por cuál era el voto y se tomaba el primero con ese teléfono: el voto quedaba en el asistente
equivocado o respondía «ya votaron». El id pasa a `vt:{tenant}:{pregunta}:{opcion}:{asistente}` (150
caracteres; las filas de lista admiten 200) y solo vota si ese asistente es de la reunión de la
pregunta y su teléfono es el del mensaje. Los botones ya enviados, sin asistente, siguen votando
cuando el teléfono es de un solo asistente de la reunión; si es de varios no se adivina: se reenvía
la pregunta, con botones nuevos, a los presentes que faltan por votarla.

**2026-12-24: un celular, un asistente por asamblea.** La causa de los votos cruzados era que la mesa
podía registrar el mismo celular en asistentes distintos. Quien va a votar con un solo celular es un
solo asistente que reúne varios inmuebles (propios o con poder) y vota una vez por todos, así que el
registro rechaza el número repetido (409 `telefono_en_uso`), dice quién lo tiene y la mesa le agrega el
inmueble a ese asistente o escribe otro número. Se compara el número ya normalizado, venga de la mesa,
del censo o de un registro adelantado, y solo dentro de la misma reunión. No es una restricción de la
base de datos: hay asistentes anteriores que lo repiten y la consulta por escrito toma los celulares
del censo; para ellos el botón de voto lleva el asistente.

**2026-12-26: un solo enlace en la convocatoria y videollamada al ingresar.** El correo traía dos
enlaces (confirmar que se recibió y registrarse) y la gente sigue uno. Queda uno, el personal
(`/recibido/…#t=`), que en la misma pantalla confirma, registra, muestra el estado y abre la
papeleta; también va en la plantilla de WhatsApp, dentro del cuarto parámetro para no volver a
aprobarla. El token ya identifica a la persona, por eso la página trae sus inmuebles con el código
de registro. El enlace de la videollamada deja de publicarse en mensajes y páginas sin sesión: sin
él no se convoca una virtual ni una mixta, y se entrega en la papeleta **al registrar el ingreso**,
de modo que quien está en la videollamada cuenta para el quórum. Como no viaja en los mensajes, se
puede cambiar después de convocar sin reenviar nada. En una mixta la persona dice al registrarse si
irá al salón o se conectará; es un dato para la mesa, que decide al aprobar. Riesgo aceptado: quien
ya entró puede reenviar el enlace de la videollamada; el voto y el quórum no dependen de ella.
