# Guía paso a paso: probar en local y desplegar en un VPS Ubuntu

Para quien va a **abrir el software, entrar y probarlo**. Tiene dos partes:

- **Parte A**: levantar todo en su equipo (backend, correo de prueba y, opcional, la web).
- **Parte B**: llevarlo a un VPS Ubuntu (con HestiaCP) para que lo use más gente.

Esta guía es el recorrido corto. Los detalles de operación (Nginx completo, respaldos,
tamaños de servidor, prueba de carga) están en [`despliegue.md`](despliegue.md); los estándares,
en [`../AGENTS.md`](../AGENTS.md).

> **Mantenimiento de esta guía.** Si un cambio toca comandos, variables de entorno, puertos,
> pasos de arranque, el primer acceso, la imagen, el compose o el despliegue, esta guía se
> actualiza **en el mismo commit** (AGENTS.md §11 y la skill `nueva-funcionalidad`).

---

## Qué se levanta y en qué puerto

| Pieza | Puerto | Para qué |
|---|---|---|
| API (`dad_copropiedad_api`) | `8080` | REST, WebSocket del tablero en vivo y documentación interactiva en `/docs` |
| Gateway (`dad_copropiedad_gateway`) | `8081` | Webhook de WhatsApp y **envío de correos y avisos** (outbox) |
| PostgreSQL 18 | `5432` | Base de datos (en Docker) |
| Mailpit | `8025` (web) · `1025` (SMTP) | Bandeja que atrapa los correos de prueba; nada sale a internet |
| Web (repo `dad_copropiedad_front`) | `5173` | Interfaz Vue. **Opcional**: el backend se puede probar solo con `/docs` |

---

# Parte A. Probar en local

## A1. Requisitos (una sola vez)

- **Rust** con `rustup` (la versión exacta se instala sola por `rust-toolchain.toml`):
  `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`
- **Docker** con Compose, y **Make**.
- Compilación nativa: `sudo apt install build-essential pkg-config`.
- Los puertos `5432`, `8080`, `8081`, `8025` y `1025` libres. Si ya usa el `5432` (otro
  PostgreSQL), cambie `POSTGRES_PORT` **y** el puerto en `DATABASE_URL`/`APP_DATABASE_URL` del `.env`.

## A2. Preparar el backend

```bash
cd dad_copropiedad_back
make herramientas   # una vez: sqlx-cli, nextest, bacon, etc. (tarda unos minutos)
make setup          # crea .env desde .env.example, levanta PostgreSQL + Mailpit y migra
```

`make setup` no pisa un `.env` que ya exista. El `.env.example` ya trae valores de desarrollo
que funcionan tal cual (no hay que editar nada para probar).

> Si ya tenía el volumen de PostgreSQL de una versión anterior y la API dice que el rol
> `dad_app` no puede entrar: `make reiniciar-bd` (**borra** los datos locales).

## A3. Arrancar la API y el gateway

En **una sola terminal**:

```bash
make iniciar    # contenedores + migraciones + API (:8080) y gateway (:8081)
```

`Ctrl+C` detiene la API y el gateway; si uno de los dos falla, también se detiene el otro. Para
ver sus salidas por separado, use `make api` y `make gateway` en dos terminales.

La primera compilación es lenta (varios minutos); las siguientes son incrementales.

> **No omita el gateway.** Los correos del sistema (el código para definir una contraseña,
> las recuperaciones, los comprobantes) los **envía el gateway**: sin él quedan en cola y
> nunca llegan a Mailpit.

Compruebe que todo está vivo:

```bash
curl localhost:8080/health   # {"status":"ok","version":"…"}
curl localhost:8080/ready    # {"status":"ok","database":"ok"}
```

- Documentación interactiva de la API: <http://localhost:8080/docs>
- Correos de prueba: <http://localhost:8025>

## A4. Crear el primer usuario y entrar

No hay usuarios al principio. Cree el **superusuario** de la plataforma:

```bash
make superusuario USUARIO=admin CORREO=admin@ejemplo.co NOMBRE="Admin Pruebas"
# pide la contraseña (mínimo 10 caracteres) sin mostrarla
```

**Entrar desde `/docs` (la forma más directa):**

1. Abra <http://localhost:8080/docs>.
2. Busque `POST /api/v1/auth/sesion` y envíe:
   ```json
   { "identificador": "admin", "contrasena": "<su contraseña>" }
   ```
   (`identificador` es el usuario **o** el correo.)
3. La respuesta trae `tokens.token_acceso`. Cópielo y péguelo en **Authorize** (esquema `bearer`).
   Desde ahí todas las rutas protegidas funcionan. El token de acceso dura 30 minutos; la
   renovación es `POST /api/v1/auth/sesion/renovar`.

En desarrollo `PLATAFORMA_EXIGE_SEGUNDO_FACTOR=false`, así que **no pide código TOTP**. En
producción sí (ver B7).

**Entrar desde la web** (si levantó el frontend, ver A6): vaya a <http://localhost:5173> y use
el mismo usuario y contraseña.

## A5. Crear una copropiedad de prueba y su administrador

El superusuario administra la plataforma; los datos de una copropiedad los trabaja su
administrador. Con el token del superusuario en **Authorize**:

1. **Crear la copropiedad.** `POST /api/v1/plataforma/copropiedades`:
   ```json
   {
     "nombre": "Conjunto Residencial Alameda",
     "administrador": { "nombre": "Ana Pérez", "correo": "ana@ejemplo.co", "usuario": "ana.perez" }
   }
   ```
   Se crea la cuenta de Ana y se le envía un **código de 72 h** por correo para definir su
   contraseña (llega a Mailpit si el gateway está corriendo).
2. **Definir la contraseña de Ana.** Abra <http://localhost:8025>, copie el código y llame
   `POST /api/v1/auth/contrasena/restablecer`:
   ```json
   { "correo": "ana@ejemplo.co", "codigo": "<código del correo>", "contrasena_nueva": "<mínimo 10 caracteres>" }
   ```
3. **Habilitar módulos** (cada uno se contrata por separado). `POST
   /api/v1/plataforma/copropiedades/{copropiedad_id}/modulos` con `{ "modulo": "asambleas" }`.
   Valores: `contabilidad`, `contabilidad_ph`, `facturacion_electronica`, `bienes_comunes`,
   `control_acceso`, `asambleas`, `gestion_administrativa`, `nomina`. Lo básico (identidad,
   bienes privados y censo) no necesita módulo.
4. **Entrar como Ana** con `POST /api/v1/auth/sesion` (`ana.perez` + su contraseña) y probar los
   endpoints de `/api/v1/copropiedades/{copropiedad_id}/…`. `GET …/capacidades` muestra sus
   permisos y los módulos habilitados.

**Atajo sin correo** (solo desarrollo, `REGISTRO_ABIERTO=true`): cree la cuenta con
`POST /api/v1/auth/registro` (`nombre`, `usuario`, `correo`, `contrasena`) y use su `id` como
`administrador_cuenta_id` en el paso 1, en lugar de `administrador`.

**Datos de ejemplo en bloque** (opcional): `dad_carga` siembra varias copropiedades con bienes
privados y asambleas por la API. Está pensada para pruebas de carga y deja datos que no se
pueden borrar uno a uno (`make reiniciar-bd` limpia todo). Ver `despliegue.md` §9; para una
prueba local basta `CARGA_CONTRASENA=… CARGA_ROOT_USUARIO=admin CARGA_ROOT_CONTRASENA=…
cargo run -p carga --bin dad_carga -- sembrar --api http://localhost:8080 --copropiedades 2
--bienes 30 --plan plan.json`.

## A6. La web (opcional)

El frontend es otro repositorio (`dad_copropiedad_front`, hermano de este en
`../../front/dad_copropiedad_front`). Solo necesita Docker:

```bash
cd ../../front/dad_copropiedad_front
make instalar    # una vez
make dev         # http://localhost:5173
```

Por defecto `public/config.json` trae `"modoDemo": true` (datos simulados: cualquier usuario y
contraseña entran). Para **hablar con su backend local**, cambie a:

```json
{ "apiUrl": "http://localhost:8080", "modoDemo": false, "contactoComercial": "" }
```

`CORS_ORIGENES=http://localhost:5173` ya viene en el `.env` del backend. Si cambia el puerto de
la web, agréguelo ahí (origen exacto, sin `/` final) y reinicie la API.

## A7. Probar la mensajería de WhatsApp (opcional)

Sin credenciales de Meta el gateway **recibe** pero no **envía** (las respuestas quedan en el
outbox). Para probar de extremo a extremo hacen falta `WHATSAPP_ACCESS_TOKEN`, las plantillas
aprobadas en Meta y una URL pública que apunte a `:8081` (un túnel como `cloudflared` o `ngrok`
en desarrollo) registrada como webhook `/webhook/whatsapp`. Los correos **sí** funcionan en local
con Mailpit.

**Convocatoria de una asamblea por WhatsApp**, paso a paso:

1. En Meta, cree y apruebe la plantilla `convocatoria_asamblea` (idioma `es`, cuerpo con cuatro
   parámetros: copropiedad, título, fecha y lugar; en el cuarto va además el enlace personal).
2. En la aplicación, *Plataforma → WhatsApp*, registre la línea con su `phone_number_id`. Sin una
   línea activa no sale ninguna plantilla, aunque el chat responda.
3. Ponga su celular en la persona **representante** de un bien. Con el número de prueba de Meta,
   agréguelo también a los destinatarios permitidos.
4. `WEB_URL_PUBLICA` debe abrir desde el celular (`localhost` no sirve); reinicie la API al cambiarla.
5. Convoque, o reenvíe la convocatoria, con «WhatsApp» marcado y revise las constancias. El mensaje
   sale a **todos** los representantes con celular: use una copropiedad de prueba.

El correo de la convocatoria (y la plantilla) lleva **un solo enlace**, `…/recibido/<copropiedad>#t=…`,
armado con `WEB_URL_PUBLICA` (sin ella sale sin enlace, con los códigos): confirmar, registrarse y
entrar a la asamblea en la misma página. Una virtual o mixta no se convoca sin el enlace de la
videollamada, que cada persona ve al registrar su ingreso. Para probarlo en local, convoque una
asamblea mixta y lea el correo en Mailpit; la página es la del front y no exige sesión. La migración
`…490_codigos_y_autorregistro_asamblea` crea `codigos_registro` y `autorregistros_asamblea`.
`…500_registro_cerrado_y_asistentes_tardios` agrega el cierre del registro (`reuniones.registro_cerrado_en`), la marca de
asistente tardío y la función `nombre_de_cuenta_de_entidad`; tras actualizar, aplique `make migrar` y reinicie la API.
`…570_forma_asistencia_autorregistro` guarda si quien se registra irá al salón o se conectará.
`…550_autorizaciones_registro` guarda quién autoriza reabrir el registro o un ingreso tardío. El contrato cambia
(`autorizar_tardio` → `autorizacion_tardio`): despliegue la API y el cliente web juntos.
`…560_abstencion_calculada` quita la opción «Abstención» de las preguntas sí/no sin abrir: ahora se calcula al cerrar.
`…510_videos_de_proyeccion` agrega `videos_reunion` y admite `video/mp4` y `video/webm` en `archivos`; los videos de la proyección
se suben desde «Convocar» (hasta 24 MB cada uno, 5 por asamblea) o se definen por URL, y suenan sin sonido hasta que se activa.

## A8. Problemas frecuentes

| Síntoma | Causa y solución |
|---|---|
| `address already in use` al levantar | Otro servicio usa `5432`, `8080`, `8081`, `8025` o `1025`: deténgalo o cambie el puerto en `.env`. |
| La API no arranca: «rol privilegiado» o `dad_app` no entra | Volumen viejo sin el rol `dad_app`: `make reiniciar-bd`. |
| `/ready` responde `database: error` | Contenedores caídos: `make up` y `make ps`. |
| No llega el correo del código | El gateway no está corriendo (`make iniciar` o `make gateway`) o el código ya venció (72 h): pida otro con `POST /auth/contrasena/recuperar`. |
| `429 demasiadas_peticiones` al probar el login | Límite de intentos por minuto: espere, o suba `LIMITE_AUTH_POR_MINUTO` en `.env`. |
| Cuenta bloqueada por 15 min | 5 contraseñas erróneas seguidas. |
| `cargo` se queja de `sqlx` / consulta no verificada | Falta la BD arriba o `.sqlx/` desactualizado: `make up` y, si cambió una consulta, `make sqlx-prepare`. |
| La web muestra datos que no son suyos | Está en `modoDemo: true` (A6). |

Para detener todo: `Ctrl+C` y `make down` (conserva los datos). `make reiniciar-bd`
borra la base local.

---

# Parte B. Desplegar en un VPS Ubuntu

El VPS **no compila nada**: ejecuta la imagen Docker que publica el CI. Arquitectura:
Nginx (HestiaCP, con TLS) → API en `127.0.0.1:8080` y gateway en `127.0.0.1:8081`, con
PostgreSQL solo en la red interna de Docker.

## B1. Qué necesita antes de empezar

- Un VPS Ubuntu (4 GB de RAM es el mínimo cómodo con HestiaCP; tabla de tamaños en
  `despliegue.md` §9) con acceso SSH.
- Dos subdominios apuntando al VPS: `api.<dominio>` (API), `wa.<dominio>` (webhook de Meta) y,
  si despliega la web, `app.<dominio>`.
- La imagen publicada: el CI la sube a `ghcr.io/barale2906/dad_copropiedad_back:sha-<commit>`
  en cada push a `main` (etiqueta de 7 caracteres, nunca `latest`). Anote el commit que va a
  desplegar (`git rev-parse --short=7 HEAD` en `main`) y confirme que su CI está en verde.
- Un token de GitHub con permiso `read:packages` (el paquete es privado).

## B2. Preparar el VPS (una sola vez)

```bash
# En el VPS
sudo apt-get update && sudo apt-get install -y ca-certificates curl openssl
curl -fsSL https://get.docker.com | sudo sh        # Docker Engine + plugin compose
sudo usermod -aG docker "$USER"                     # cierre sesión y vuelva a entrar
sudo mkdir -p /opt/dad && sudo chown "$USER" /opt/dad
echo "$GHCR_TOKEN" | docker login ghcr.io -u <usuario-github> --password-stdin
```

Desde su equipo, en la raíz del repositorio, copie lo único que el VPS necesita del código:

```bash
scp docker-compose.prod.yml usuario@vps:/opt/dad/
scp -r docker usuario@vps:/opt/dad/        # scripts de inicio de PostgreSQL
```

## B3. Crear `.env.produccion` (secretos; nunca en git)

En el VPS, en `/opt/dad`. Genere los secretos y arme el archivo (use contraseñas **hexadecimales**:
van dentro de URLs):

```bash
cd /opt/dad
DOM=ejemplo.co                      # su dominio
PGPASS=$(openssl rand -hex 24); APPPASS=$(openssl rand -hex 24)
cat > .env.produccion <<EOF
# --- PostgreSQL (se crean la primera vez que arranca el contenedor) ---
POSTGRES_USER=dad
POSTGRES_PASSWORD=$PGPASS
POSTGRES_DB=dad_copropiedad
APP_DB_PASSWORD=$APPPASS
DATABASE_URL=postgres://dad:$PGPASS@postgres:5432/dad_copropiedad
APP_DATABASE_URL=postgres://dad_app:$APPPASS@postgres:5432/dad_copropiedad
RUN_MIGRATIONS=false

# --- Servicios ---
APP_HOST=0.0.0.0
APP_PORT=8080
GATEWAY_PORT=8081
LOG_FORMAT=json
API_DOCS_HABILITADA=false
PLATAFORMA_EXIGE_SEGUNDO_FACTOR=true
REGISTRO_ABIERTO=false
CONFIAR_PROXY=true
CORS_ORIGENES=https://app.$DOM
WEB_URL_PUBLICA=https://app.$DOM

# --- Secretos propios (rotarlos invalida enlaces y QR vigentes) ---
ARCHIVOS_SECRETO_ENLACES=$(openssl rand -hex 32)
ACCESO_QR_SECRETO=$(openssl rand -hex 32)
FACTURACION_CLAVE_MAESTRA=$(openssl rand -hex 32)
ARCHIVOS_URL_PUBLICA=https://api.$DOM

# --- WhatsApp (valores de su app en Meta; el gateway no arranca sin los dos primeros) ---
WHATSAPP_VERIFY_TOKEN=$(openssl rand -hex 16)
WHATSAPP_APP_SECRET=<app secret de Meta>
WHATSAPP_ACCESS_TOKEN=

# --- Correo saliente (buzón creado en HestiaCP) ---
SMTP_HOST=mail.$DOM
SMTP_PUERTO=587
SMTP_SEGURIDAD=starttls
SMTP_USUARIO=no-responder@$DOM
SMTP_CONTRASENA=<contraseña del buzón>
SMTP_REMITENTE="DAD Copropiedad <no-responder@$DOM>"
SMTP_MAX_POR_MINUTO=20
EOF
chmod 600 .env.produccion
```

Después revise el archivo: complete lo que quedó entre `< >`. **Respalde `.env.produccion` en el
gestor de secretos del equipo**; en particular `FACTURACION_CLAVE_MAESTRA` (sin ella no se
pueden descifrar los certificados de firma guardados). El resto de variables opcionales
(límites de peticiones, `FCM_CREDENCIALES` para push, tamaños de memoria `PG_*`) están
comentadas en `.env.example` y en `despliegue.md` §2 y §9.

## B4. Primer arranque

```bash
cd /opt/dad
alias dc='docker compose -f docker-compose.prod.yml --env-file .env.produccion'
export IMAGEN=ghcr.io/barale2906/dad_copropiedad_back:sha-<commit>   # nunca latest

dc up -d postgres                  # crea la BD y el rol dad_app (solo la primera vez)
dc run --rm migracion              # aplica las migraciones (paso explícito)
dc up -d api gateway
curl -fsS http://127.0.0.1:8080/ready      # {"status":"ok","database":"ok"}
```

Cree el **primer superusuario** (la contraseña se lee sin mostrarla ni guardarla en el historial):

```bash
read -rs -p "Contraseña del superusuario: " DAD_ADMIN_CONTRASENA; echo
export DAD_ADMIN_CONTRASENA
dc run --rm -e DAD_ADMIN_CONTRASENA api \
  dad_admin crear-superusuario --usuario <usuario> --correo <correo> --nombre "<Nombre>"
unset DAD_ADMIN_CONTRASENA
```

## B5. Publicar con Nginx y TLS (HestiaCP)

1. En HestiaCP cree los dominios `api.<dominio>` y `wa.<dominio>` (y `app.<dominio>` para la web)
   y active **SSL con Let's Encrypt** en cada uno.
2. A `api.<dominio>` aplíquele la plantilla Nginx personalizada de `despliegue.md` §6: proxy a
   `127.0.0.1:8080`, cabecera `X-Real-IP`, `client_max_body_size 30m` y el bloque del WebSocket
   del tablero en vivo.
3. A `wa.<dominio>` aplíquele el mismo `location /` apuntando a `127.0.0.1:8081`.
4. No agregue cabeceras `Access-Control-*` en Nginx: la API responde el CORS por sí misma.

Verifique desde fuera: `curl https://api.<dominio>/health`.

## B6. Publicar la web (opcional)

En el repositorio `dad_copropiedad_front`:

```bash
make paquete VERSION=0.1.0           # genera dad-front-0.1.0.tar.gz y su .sha256
```

Copie y descomprima el paquete en el directorio público de `app.<dominio>` y edite **en el
servidor** su `config.json`:

```json
{ "apiUrl": "https://api.<dominio>", "modoDemo": false, "contactoComercial": "ventas@<dominio>" }
```

En el Nginx de `app.<dominio>` copie las directivas de `docker/nginx.conf` del frontend (vuelta
a `index.html`, caché larga en `/assets/` y `no-store` en `config.json`). El origen
`https://app.<dominio>` debe estar en `CORS_ORIGENES` del backend (B3).

## B7. Primer ingreso en producción

1. Entre con el superusuario (web o `POST https://api.<dominio>/api/v1/auth/sesion`).
2. **Active el segundo factor** (`POST /api/v1/yo/segundo-factor`: devuelve el secreto y un
   `otpauth://`; escanéelo en su app autenticadora y confírmelo con
   `POST /yo/segundo-factor/confirmar`). La consola de plataforma lo exige. Desde entonces el
   inicio de sesión devuelve un desafío y se completa con
   `POST /auth/sesion/segundo-factor`.
3. Cree la primera copropiedad y su administrador como en A5. En producción no hay `/docs`
   (`API_DOCS_HABILITADA=false`): use la web o el cliente que prefiera con el contrato
   `apps/api/openapi.json`. El código para definir contraseña le llega al administrador por el
   SMTP de HestiaCP.
4. Registre en Meta el webhook `https://wa.<dominio>/webhook/whatsapp` con su
   `WHATSAPP_VERIFY_TOKEN`.

## B8. Verificación después de cada despliegue

- `GET /health` y `GET /ready` responden 200.
- `dc logs --since 5m api gateway`: sin errores de arranque; el gateway informa los canales
  activos (correo, WhatsApp, push) y los workers iniciados.
- Un inicio de sesión de prueba y, si se tocó un módulo, una operación de ese módulo.

## B9. Actualizar a una versión nueva

```bash
cd /opt/dad
# 1. Respaldo ANTES (BD y archivos): ver despliegue.md §7
dc exec -T postgres pg_dump -U dad -Fc dad_copropiedad > respaldo-$(date +%F).dump
# 2. Nueva imagen
export IMAGEN=ghcr.io/barale2906/dad_copropiedad_back:sha-<nuevo>
dc pull
# 3. Migraciones, y luego los servicios
dc run --rm migracion
dc up -d api gateway
# 4. Verificar (B8)
```

Si algo sale mal, **volver atrás** (revertir migraciones con la imagen nueva y bajar la imagen)
está en `despliegue.md` §5; es destructivo y exige el respaldo del paso 1. Los respaldos
diarios, la restauración y el acceso a la BD por túnel SSH están en `despliegue.md` §7.

## B10. Problemas frecuentes en el VPS

| Síntoma | Causa y solución |
|---|---|
| `pull access denied` al hacer `dc pull` | Falta `docker login ghcr.io` con un token `read:packages`, o la etiqueta `sha-…` no existe (CI sin terminar o no es `main`). |
| `defina IMAGEN` | Falta `export IMAGEN=…` en esa sesión de shell. |
| `api` o `gateway` se reinician en bucle | `dc logs api`: casi siempre falta una variable obligatoria (`ARCHIVOS_SECRETO_ENLACES`, `ACCESO_QR_SECRETO`, `WHATSAPP_VERIFY_TOKEN`/`WHATSAPP_APP_SECRET`, `ARCHIVOS_URL_PUBLICA`). |
| La API se niega a arrancar por «rol privilegiado» | `APP_DATABASE_URL` debe usar `dad_app`, no el dueño del esquema. |
| La web da error de CORS | El origen exacto de la web no está en `CORS_ORIGENES` (o lleva `/` final); corrija y `dc up -d api`. |
| Todos los usuarios comparten el límite de peticiones | Falta `proxy_set_header X-Real-IP $remote_addr;` en Nginx (con `CONFIAR_PROXY=true`). |
| No salen correos | `SMTP_*` incompleto, o el gateway no corre: `dc logs gateway`. |
| `502` desde Nginx | El contenedor no está arriba (`dc ps`) o Nginx apunta a otro puerto. |
