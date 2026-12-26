//! Pruebas funcionales del plan 06 (asambleas y votaciones) sobre el router real y PostgreSQL
//! (rol `dad_app`): flujo completo por HTTP, permisos del operador, papeleta virtual, hoja de
//! rótulos, acta en PDF, reportes y líneas de WhatsApp de la plataforma.

use crate::comun;

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use comun::{MIGRACIONES, Ph, ph};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

/// Copropiedad con el módulo de asambleas y `n` bienes de coeficiente `coef`, cada uno con un
/// propietario representante (`Propietario B-000i`, teléfono `573001000000 + i`).
async fn ph_con_bienes(pool: PgPool, n: usize, coef: &str) -> (Ph, Vec<String>, Vec<String>) {
    let ph = ph(pool).await;
    ph.habilitar("asambleas").await;
    let tenant: Uuid = ph.id.parse().expect("uuid");
    let bienes: Vec<Uuid> = (0..n).map(|_| Uuid::now_v7()).collect();
    let personas: Vec<Uuid> = (0..n).map(|_| Uuid::now_v7()).collect();
    let codigos: Vec<String> = (0..n).map(|i| format!("B-{i:04}")).collect();
    let telefonos: Vec<String> = (0..n).map(|i| format!("5730010000{i:02}")).collect();
    let db = &ph.api.duenio;
    sqlx::query(
        "INSERT INTO bienes_privados (id, tenant_id, codigo, coeficiente)
         SELECT b, $1, c, $4::numeric FROM UNNEST($2::uuid[], $3::text[]) AS x (b, c)",
    )
    .bind(tenant)
    .bind(&bienes)
    .bind(&codigos)
    .bind(coef)
    .execute(db)
    .await
    .expect("bienes");
    sqlx::query(
        "INSERT INTO personas (id, tenant_id, nombre, telefono)
         SELECT p, $1, 'Propietario ' || c, t FROM UNNEST($2::uuid[], $3::text[], $4::text[]) AS x (p, c, t)",
    )
    .bind(tenant)
    .bind(&personas)
    .bind(&codigos)
    .bind(&telefonos)
    .execute(db)
    .await
    .expect("personas");
    sqlx::query(
        "INSERT INTO titularidades (id, tenant_id, bien_privado_id, persona_id, tipo, porcentaje,
                                    es_representante, vigente_desde)
         SELECT gen_random_uuid(), $1, b, p, 'propietario', 100, TRUE, now() - interval '1 day'
         FROM UNNEST($2::uuid[], $3::uuid[]) AS x (b, p)",
    )
    .bind(tenant)
    .bind(&bienes)
    .bind(&personas)
    .execute(db)
    .await
    .expect("titularidades");
    sqlx::query(
        "INSERT INTO lineas_whatsapp (id, phone_number_id, numero_visible, nombre)
         VALUES (gen_random_uuid(), 'PNID', '+57 300', 'Línea')",
    )
    .execute(db)
    .await
    .expect("línea");
    (
        ph,
        bienes.iter().map(Uuid::to_string).collect(),
        personas.iter().map(Uuid::to_string).collect(),
    )
}

fn id(v: &Value) -> String {
    v["id"].as_str().expect("id").to_owned()
}

async fn ok(
    ph: &Ph,
    metodo: Method,
    ruta: &str,
    cuerpo: Option<Value>,
    esperado: StatusCode,
) -> Value {
    let (s, v) = ph.pedir(metodo, ruta, cuerpo).await;
    assert_eq!(s, esperado, "{ruta}: {v}");
    v
}

/// Reunión convocada y con el registro abierto.
async fn en_registro(ph: &Ph) -> String {
    en_registro_con(ph, json!({ "max_bienes_apoderado": 2 }), &[]).await
}

/// Como [`en_registro`], con otra configuración y el listado de morosos (fijado al convocar).
async fn en_registro_con(ph: &Ph, configuracion: Value, morosos: &[&str]) -> String {
    let fecha = (chrono::Utc::now() + chrono::Duration::days(20)).to_rfc3339();
    let r = ok(
        ph,
        Method::POST,
        "/asambleas",
        Some(json!({
            "titulo": "Asamblea ordinaria 2027", "tipo": "ordinaria", "modalidad": "presencial",
            "fecha_programada": fecha, "lugar": "Salón comunal",
            "configuracion": configuracion
        })),
        StatusCode::CREATED,
    )
    .await;
    let r = id(&r);
    let c = ok(
        ph,
        Method::POST,
        &format!("/asambleas/{r}/convocatoria"),
        Some(json!({})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(c["bienes_padron"], 3);
    if !morosos.is_empty() {
        ok(
            ph,
            Method::PUT,
            &format!("/asambleas/{r}/morosos"),
            Some(json!({ "codigos": morosos })),
            StatusCode::OK,
        )
        .await;
    }
    ok(
        ph,
        Method::POST,
        &format!("/asambleas/{r}/transiciones"),
        Some(json!({ "accion": "abrir_registro" })),
        StatusCode::OK,
    )
    .await;
    r
}

async fn votar(
    ph: &Ph,
    token: &str,
    ruta: &str,
    clave: &str,
    cuerpo: Value,
) -> (StatusCode, Value) {
    let req = Request::post(format!("{}{ruta}", ph.base))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", clave)
        .body(Body::from(cuerpo.to_string()))
        .expect("petición");
    let res = ph.api.router.clone().oneshot(req).await.expect("router");
    let s = res.status();
    let b = to_bytes(res.into_body(), usize::MAX).await.expect("cuerpo");
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn sin_el_modulo_no_hay_asambleas(pool: PgPool) {
    let ph = ph(pool).await;
    let (s, v) = ph.pedir(Method::GET, "/asambleas", None).await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::FORBIDDEN, &json!("modulo_no_habilitado"))
    );
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn un_celular_ya_registrado_ofrece_sumar_el_inmueble_a_ese_asistente(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let r = en_registro(&ph).await;
    let asistentes = format!("/asambleas/{r}/asistentes");
    let registro = |i: usize, telefono: &str| json!({ "persona_id": personas[i], "bienes_propios": [bienes[i]], "telefono": telefono });
    let ana = ok(
        &ph,
        Method::POST,
        &asistentes,
        Some(registro(0, "3001112233")),
        StatusCode::CREATED,
    )
    .await;
    let (s, v) = ph
        .pedir(
            Method::POST,
            &asistentes,
            Some(registro(1, "+57 300 111 2233")),
        )
        .await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::CONFLICT, &json!("telefono_en_uso")),
        "{v}"
    );
    let nombre = ana["asistente"]["nombre"].as_str().expect("nombre");
    assert!(
        v["error"]["mensaje"]
            .as_str()
            .is_some_and(|m| m.contains(nombre)),
        "dice quién lo tiene: {v}"
    );

    // La salida que se ofrece: ese inmueble, con poder, al asistente que ya tiene el celular.
    let ana = ok(
        &ph,
        Method::POST,
        &format!("{asistentes}/{}/poderes", id(&ana["asistente"])),
        Some(json!({ "bien_privado_id": bienes[1] })),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(ana["bienes"].as_array().map(Vec::len), Some(2));
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn flujo_completo_de_una_asamblea_por_la_api(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let r = en_registro(&ph).await;

    // La mesa busca el bien y registra al propietario con un poder y un rótulo.
    let m = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/mesa?texto=b-0000"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(m[0]["representante_persona_id"], json!(personas[0]));
    let reg = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/asistentes"),
        Some(json!({
            "persona_id": personas[0], "bienes_propios": [bienes[0]],
            "poderes": [{ "bien_privado_id": bienes[1] }], "rotulo": "r-0001"
        })),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(reg["asistente"]["presente"], true);
    assert_eq!(reg["asistente"]["rotulo"], "R-0001");
    assert_eq!(reg["asistente"]["bienes"].as_array().map(Vec::len), Some(2));
    let token = reg["token_papeleta"].as_str().expect("token").to_owned();
    // Un bien en un solo asistente.
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!("/asambleas/{r}/asistentes"),
            Some(json!({ "persona_id": personas[2], "bienes_propios": [bienes[2]], "poderes": [{ "bien_privado_id": bienes[1] }] })),
        )
        .await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::CONFLICT, &json!("conflicto")),
        "{v}"
    );

    let q = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/quorum"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(q["unidades_presentes"], 2);
    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/transiciones"),
        Some(json!({ "accion": "instalar" })),
        StatusCode::OK,
    )
    .await;

    // Pregunta sí/no abierta; el puesto de escaneo registra el voto del rótulo.
    let p = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/preguntas"),
        Some(json!({ "enunciado": "¿Aprueba el presupuesto?", "tipo": "si_no" })),
        StatusCode::CREATED,
    )
    .await;
    let pid = id(&p);
    let si = p["opciones"][0]["id"].clone();
    ok(
        &ph,
        Method::PUT,
        &format!("/asambleas/{r}/preguntas/{pid}/estado"),
        Some(json!({ "accion": "abrir" })),
        StatusCode::OK,
    )
    .await;
    let ruta_voto = format!("/asambleas/{r}/preguntas/{pid}/votos");
    let cuerpo = json!({ "rotulo": "R-0001", "opciones": [si], "canal": "rotulo" });
    let (s, v) = votar(&ph, &ph.admin, &ruta_voto, "lectura-1", cuerpo.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["registrado"], true);
    assert_eq!(v["bienes"].as_array().map(Vec::len), Some(2));
    let (_, reintento) = votar(&ph, &ph.admin, &ruta_voto, "lectura-1", cuerpo.clone()).await;
    assert_eq!(reintento["registrado"], false);
    let (s, v) = votar(&ph, &ph.admin, &ruta_voto, "lectura-2", cuerpo).await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::CONFLICT, &json!("ya_voto"))
    );

    let t = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/tablero"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(t["hay_quorum"], true);
    assert_eq!(
        t["preguntas_abiertas"][0]["escrutinio"]["votantes"]["unidades"],
        2
    );

    // Papeleta virtual: el token es la credencial.
    let papeleta = |token: &str| {
        Request::get(format!("{}/papeleta", ph.base))
            .header("x-papeleta", token)
            .body(Body::empty())
            .expect("petición")
    };
    let res = ph
        .api
        .router
        .clone()
        .oneshot(papeleta(&token))
        .await
        .expect("router");
    assert_eq!(res.status(), StatusCode::OK);
    let b = to_bytes(res.into_body(), usize::MAX).await.expect("cuerpo");
    let v: Value = serde_json::from_slice(&b).expect("json");
    assert_eq!(v["preguntas_abiertas"][0]["ya_voto"], true);
    let res = ph
        .api
        .router
        .clone()
        .oneshot(papeleta("falso"))
        .await
        .expect("router");
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // Cierre, detalle nominal, cierre de la reunión y acta.
    let c = ok(
        &ph,
        Method::PUT,
        &format!("/asambleas/{r}/preguntas/{pid}/estado"),
        Some(json!({ "accion": "cerrar" })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(c["estado"], "cerrada");
    let res = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/preguntas/{pid}/resultados"),
        None,
        StatusCode::OK,
    )
    .await;
    let e = &res["escrutinio"];
    assert_eq!(e["decision"]["decision"], "aprobada");
    assert_eq!(e["opciones"].as_array().map(Vec::len), Some(2));
    assert_eq!(e["abstencion"]["conteo"]["unidades"], 0);
    let d = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/preguntas/{pid}/detalle"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(d.as_array().map(Vec::len), Some(2));
    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/transiciones"),
        Some(json!({ "accion": "cerrar" })),
        StatusCode::OK,
    )
    .await;
    let acta = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/acta"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(acta["acta_estado"], "generada");
    assert!(acta["acta_archivo_id"].is_string());
    let (s, v) = ph
        .pedir(
            Method::PUT,
            &format!("/asambleas/{r}/acta/estado"),
            Some(json!({ "paso": "aprobar" })),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "sin el escaneo firmado: {v}");

    // Reportes.
    let (s, tipo, csv) = ph
        .api
        .pedir_texto(
            &format!("{}/asambleas/{r}/reportes/asistencia?formato=csv", ph.base),
            &ph.admin,
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(tipo.starts_with("text/csv"));
    assert!(csv.contains("B-0001") && csv.contains("apoderado"));
    let costo = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/reportes/costo-whatsapp"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(costo["moneda"], "COP");
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn solo_el_operador_registra_votos_y_el_residente_no(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let r = en_registro(&ph).await;
    let reg = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/asistentes"),
        Some(json!({ "persona_id": personas[0], "bienes_propios": [bienes[0]], "poderes": [{ "bien_privado_id": bienes[1] }] })),
        StatusCode::CREATED,
    )
    .await;
    let asistente = reg["asistente"]["id"].clone();
    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/transiciones"),
        Some(json!({ "accion": "instalar" })),
        StatusCode::OK,
    )
    .await;
    let p = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/preguntas"),
        Some(json!({ "enunciado": "¿Aprueba?", "tipo": "si_no" })),
        StatusCode::CREATED,
    )
    .await;
    let pid = id(&p);
    ok(
        &ph,
        Method::PUT,
        &format!("/asambleas/{r}/preguntas/{pid}/estado"),
        Some(json!({ "accion": "abrir" })),
        StatusCode::OK,
    )
    .await;

    let asignar = |usuario: &'static str, rol: &'static str| {
        let ph = &ph;
        async move {
            let cuenta = ph.api.registrar(usuario).await;
            let (_, roles) = ph.pedir_entidad(Method::GET, "/roles", None).await;
            let rol = roles
                .as_array()
                .and_then(|v| v.iter().find(|x| x["codigo"] == rol))
                .map(id)
                .expect("rol");
            let (s, v) = ph
                .pedir_entidad(
                    Method::POST,
                    "/asignaciones",
                    Some(json!({ "cuenta_id": cuenta, "rol_id": rol })),
                )
                .await;
            assert_eq!(s, StatusCode::CREATED, "/asignaciones: {v}");
            ph.api.token(usuario).await
        }
    };
    let residente = asignar("residente1", "residente").await;
    let operador = asignar("operador1", "operador_asamblea").await;
    let cuerpo = json!({ "asistente_id": asistente, "opciones": [p["opciones"][1]["id"]], "canal": "presencial" });
    let ruta = format!("/asambleas/{r}/preguntas/{pid}/votos");
    let (s, v) = votar(&ph, &residente, &ruta, "k", cuerpo.clone()).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{v}");
    let (s, v) = votar(&ph, &operador, &ruta, "k", cuerpo).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    // Sin `Idempotency-Key` la petición está mal formada.
    let (s, _) = ph
        .pedir(
            Method::POST,
            &ruta,
            Some(json!({ "asistente_id": asistente, "opciones": [], "canal": "presencial" })),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn hoja_de_rotulos_en_pdf(pool: PgPool) {
    let (ph, _, _) = ph_con_bienes(pool, 1, "1").await;
    let req = Request::post(format!("{}/asambleas/rotulos", ph.base))
        .header(header::AUTHORIZATION, format!("Bearer {}", ph.admin))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "prefijo": "R-", "desde": 1, "cantidad": 12 }).to_string(),
        ))
        .expect("petición");
    let res = ph.api.router.clone().oneshot(req).await.expect("router");
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_TYPE], "application/pdf");
    let b = to_bytes(res.into_body(), usize::MAX).await.expect("cuerpo");
    assert!(b.starts_with(b"%PDF-"));
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn los_rotulos_no_exigen_prefijo_y_salen_solo_con_numeros(pool: PgPool) {
    let (ph, _, _) = ph_con_bienes(pool, 1, "1").await;
    for cuerpo in [
        json!({ "desde": 1, "cantidad": 12 }),
        json!({ "prefijo": "", "desde": 1, "cantidad": 12, "copias": 3, "por_fila": 3 }),
    ] {
        let req = Request::post(format!("{}/asambleas/rotulos", ph.base))
            .header(header::AUTHORIZATION, format!("Bearer {}", ph.admin))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(cuerpo.to_string()))
            .expect("petición");
        let res = ph.api.router.clone().oneshot(req).await.expect("router");
        assert_eq!(res.status(), StatusCode::OK, "{cuerpo}");
        let b = to_bytes(res.into_body(), usize::MAX).await.expect("cuerpo");
        assert!(b.starts_with(b"%PDF-"));
    }
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn los_rotulos_se_imprimen_con_ejemplares_y_por_linea_y_se_validan_los_limites(pool: PgPool) {
    let (ph, _, _) = ph_con_bienes(pool, 1, "1").await;
    let pedir = |cuerpo: serde_json::Value| {
        let req = Request::post(format!("{}/asambleas/rotulos", ph.base))
            .header(header::AUTHORIZATION, format!("Bearer {}", ph.admin))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(cuerpo.to_string()))
            .expect("petición");
        ph.api.router.clone().oneshot(req)
    };
    let ok =
        pedir(json!({ "prefijo": "ASM", "desde": 1, "cantidad": 20, "copias": 6, "por_fila": 6 }))
            .await
            .expect("router");
    assert_eq!(ok.status(), StatusCode::OK);
    for malo in [
        json!({ "prefijo": "ASM", "desde": 1, "cantidad": 20, "copias": 0 }),
        json!({ "prefijo": "ASM", "desde": 1, "cantidad": 20, "copias": 21 }),
        json!({ "prefijo": "ASM", "desde": 1, "cantidad": 1000, "copias": 6 }),
        json!({ "prefijo": "ASM", "desde": 1, "cantidad": 20, "copias": 2, "por_fila": 0 }),
        json!({ "prefijo": "ASM", "desde": 1, "cantidad": 20, "copias": 2, "por_fila": 9 }),
    ] {
        let res = pedir(malo).await.expect("router");
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    let res = pedir(json!({ "prefijo": "ASM", "desde": 1, "cantidad": 2, "por_fila": "muchos" }))
        .await
        .expect("router");
    assert_eq!(
        res.status(),
        StatusCode::BAD_REQUEST,
        "un valor que no es número es una petición mal formada"
    );
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn convoca_con_poca_antelacion_reenvia_y_genera_la_planilla_de_firmas(pool: PgPool) {
    let (ph, _, _) = ph_con_bienes(pool, 2, "0.5").await;
    let fecha = (chrono::Utc::now() + chrono::Duration::days(2)).to_rfc3339();
    let r = ok(
        &ph,
        Method::POST,
        "/asambleas",
        Some(json!({
            "titulo": "Ordinaria urgente", "tipo": "ordinaria", "modalidad": "presencial",
            "fecha_programada": fecha, "lugar": "Salón comunal"
        })),
        StatusCode::CREATED,
    )
    .await;
    let r = id(&r);
    let planilla = format!("{}/asambleas/{r}/planilla-firmas", ph.base);
    let (s, _, _) = ph.api.descargar(&planilla, &ph.admin).await;
    assert_eq!(s, StatusCode::CONFLICT, "sin convocar no hay padrón");

    for ruta in ["convocatoria", "convocatoria/reenvio"] {
        let c = ok(
            &ph,
            Method::POST,
            &format!("/asambleas/{r}/{ruta}"),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
        assert_eq!(c["envios_whatsapp"], 2, "{ruta}");
    }

    let (s, tipo, pdf) = ph.api.descargar(&planilla, &ph.admin).await;
    assert_eq!((s, tipo.as_str()), (StatusCode::OK, "application/pdf"));
    assert!(pdf.starts_with(b"%PDF-"));
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn el_centro_de_operacion_lista_las_asambleas_de_todos_los_clientes(pool: PgPool) {
    let (ph, _, _) = ph_con_bienes(pool, 1, "1").await;
    let fecha = (chrono::Utc::now() + chrono::Duration::days(20)).to_rfc3339();
    ok(
        &ph,
        Method::POST,
        "/asambleas",
        Some(json!({
            "titulo": "Extraordinaria de obras", "tipo": "extraordinaria",
            "modalidad": "virtual", "fecha_programada": fecha, "enlace_video": "https://v.co/a"
        })),
        StatusCode::CREATED,
    )
    .await;
    let listar = |filtro: &str, token: String| {
        let ruta = format!("/api/v1/plataforma/asambleas{filtro}");
        let api = &ph.api;
        async move { api.pedir(Method::GET, &ruta, Some(&token), None).await }
    };

    let (s, v) = listar("?grupo=proximas", ph.root.clone()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["datos"][0]["titulo"], "Extraordinaria de obras");
    assert_eq!(v["datos"][0]["entidad_id"], ph.id.as_str());
    assert_eq!(v["datos"][0]["estado"], "borrador");
    let (_, v) = listar("?grupo=en_curso", ph.root.clone()).await;
    assert_eq!(v["datos"], json!([]));
    let (_, v) = listar("?q=no-existe", ph.root.clone()).await;
    assert_eq!(v["datos"], json!([]));

    let (s, _) = listar("", ph.admin.clone()).await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "el administrador de una PH no ve las de los demás"
    );
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn el_tablero_en_vivo_exige_sesion(pool: PgPool) {
    let (ph, _, _) = ph_con_bienes(pool, 1, "1").await;
    let r = Uuid::now_v7();
    let req = Request::get(format!("{}/asambleas/{r}/en-vivo", ph.base))
        .header(header::SEC_WEBSOCKET_PROTOCOL, "dad.v1, token-falso")
        .body(Body::empty())
        .expect("petición");
    let res = ph.api.router.clone().oneshot(req).await.expect("router");
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn lineas_de_whatsapp_de_la_plataforma(pool: PgPool) {
    let ph = ph(pool).await;
    let (s, v) = ph
        .api
        .pedir(
            Method::POST,
            "/api/v1/plataforma/whatsapp/lineas",
            Some(&ph.root),
            Some(json!({ "phone_number_id": "PNID-7", "numero_visible": "+57 300 7", "nombre": "Línea 7" })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (s, v) = ph
        .api
        .pedir(
            Method::GET,
            "/api/v1/plataforma/whatsapp/lineas",
            Some(&ph.root),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v[0]["estado"], "activa");
    let (s, _) = ph
        .api
        .pedir(
            Method::GET,
            "/api/v1/plataforma/whatsapp/lineas",
            Some(&ph.admin),
            None,
        )
        .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "el administrador de una PH no gestiona líneas"
    );
}

// ---------------------------------------------------------------------------------------------
// Mora, poderes, anulación, suspensión, cancelación y papeleta virtual
// ---------------------------------------------------------------------------------------------

/// Registra en la mesa al propietario `i` con su bien y el rótulo `R-000i`; devuelve
/// (asistente, token de la papeleta).
async fn registrar_propietario(
    ph: &Ph,
    r: &str,
    personas: &[String],
    bienes: &[String],
    i: usize,
) -> (String, String) {
    let v = ok(
        ph,
        Method::POST,
        &format!("/asambleas/{r}/asistentes"),
        Some(json!({
            "persona_id": personas[i], "bienes_propios": [bienes[i]], "rotulo": format!("r-000{i}")
        })),
        StatusCode::CREATED,
    )
    .await;
    (
        id(&v["asistente"]),
        v["token_papeleta"].as_str().expect("token").to_owned(),
    )
}

async fn transicion(ph: &Ph, r: &str, accion: &str) -> (StatusCode, Value) {
    ph.pedir(
        Method::POST,
        &format!("/asambleas/{r}/transiciones"),
        Some(json!({ "accion": accion, "motivo": "prueba" })),
    )
    .await
}

/// Pregunta sí/no abierta; devuelve (ruta de votos, id, opción «sí»).
async fn pregunta_abierta(ph: &Ph, r: &str) -> (String, String, Value) {
    let p = ok(
        ph,
        Method::POST,
        &format!("/asambleas/{r}/preguntas"),
        Some(json!({ "enunciado": "¿Aprueba el presupuesto?", "tipo": "si_no" })),
        StatusCode::CREATED,
    )
    .await;
    let pid = id(&p);
    ok(
        ph,
        Method::PUT,
        &format!("/asambleas/{r}/preguntas/{pid}/estado"),
        Some(json!({ "accion": "abrir" })),
        StatusCode::OK,
    )
    .await;
    (
        format!("/asambleas/{r}/preguntas/{pid}/votos"),
        pid,
        p["opciones"][0]["id"].clone(),
    )
}

async fn voto_rotulo(
    ph: &Ph,
    ruta: &str,
    i: usize,
    si: &Value,
    clave: &str,
) -> (StatusCode, Value) {
    let cuerpo = json!({ "rotulo": format!("R-000{i}"), "opciones": [si], "canal": "rotulo" });
    votar(ph, &ph.admin, ruta, clave, cuerpo).await
}

/// Reunión instalada con los tres propietarios presentes.
async fn instalada_con_todos(
    ph: &Ph,
    configuracion: Value,
    morosos: &[&str],
    personas: &[String],
    bienes: &[String],
) -> (String, Vec<(String, String)>) {
    let r = en_registro_con(ph, configuracion, morosos).await;
    let mut papeletas = Vec::new();
    for i in 0..3 {
        papeletas.push(registrar_propietario(ph, &r, personas, bienes, i).await);
    }
    let (s, v) = transicion(ph, &r, "instalar").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    (r, papeletas)
}

async fn unidades_presentes(ph: &Ph, r: &str) -> Value {
    ok(
        ph,
        Method::GET,
        &format!("/asambleas/{r}/quorum"),
        None,
        StatusCode::OK,
    )
    .await["unidades_presentes"]
        .clone()
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn con_efecto_sin_voto_el_moroso_hace_quorum_pero_no_vota(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let (r, _) = instalada_con_todos(
        &ph,
        json!({ "efecto_mora": "sin_voto" }),
        &["B-0001"],
        &personas,
        &bienes,
    )
    .await;
    assert_eq!(unidades_presentes(&ph, &r).await, 3);
    let (ruta, _, si) = pregunta_abierta(&ph, &r).await;

    let (s, v) = voto_rotulo(&ph, &ruta, 1, &si, "moroso").await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::CONFLICT, &json!("conflicto")),
        "{v}"
    );
    let (s, v) = voto_rotulo(&ph, &ruta, 0, &si, "al-dia").await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn con_efecto_sin_voto_ni_quorum_el_moroso_tampoco_cuenta_presente(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let (r, _) = instalada_con_todos(
        &ph,
        json!({ "efecto_mora": "sin_voto_ni_quorum" }),
        &["B-0001"],
        &personas,
        &bienes,
    )
    .await;

    assert_eq!(unidades_presentes(&ph, &r).await, 2);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn con_efecto_informativo_el_moroso_vota(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let (r, _) = instalada_con_todos(
        &ph,
        json!({ "efecto_mora": "informativo" }),
        &["B-0001"],
        &personas,
        &bienes,
    )
    .await;
    let (ruta, _, si) = pregunta_abierta(&ph, &r).await;

    let (s, v) = voto_rotulo(&ph, &ruta, 1, &si, "moroso").await;

    assert_eq!(s, StatusCode::CREATED, "{v}");
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn un_poder_rechazado_deja_al_bien_sin_representar(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let r = en_registro_con(&ph, json!({ "max_bienes_apoderado": 1 }), &[]).await;
    let (asistente, _) = registrar_propietario(&ph, &r, &personas, &bienes, 0).await;
    let poder = |bien: &str| json!({ "bien_privado_id": bien });

    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/asistentes/{asistente}/poderes"),
        Some(poder(&bienes[1])),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(unidades_presentes(&ph, &r).await, 2);
    let poderes = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/poderes"),
        None,
        StatusCode::OK,
    )
    .await;
    let poder_id = id(&poderes[0]);
    // El tope de bienes por apoderado (1) impide un segundo poder.
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!("/asambleas/{r}/asistentes/{asistente}/poderes"),
            Some(poder(&bienes[2])),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");

    let rechazo = ok(
        &ph,
        Method::PUT,
        &format!("/asambleas/{r}/poderes/{poder_id}/estado"),
        Some(json!({ "estado": "rechazado", "motivo": "firma ilegible" })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(rechazo["estado"], "rechazado");
    assert_eq!(unidades_presentes(&ph, &r).await, 1);
    let poderes = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/poderes"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(poderes[0]["estado"], "rechazado");
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn anular_una_pregunta_la_cierra_sin_resultado_y_no_admite_votos(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let (r, _) = instalada_con_todos(&ph, json!({}), &[], &personas, &bienes).await;
    let (ruta, pid, si) = pregunta_abierta(&ph, &r).await;
    assert_eq!(
        voto_rotulo(&ph, &ruta, 0, &si, "antes").await.0,
        StatusCode::CREATED
    );

    let anulada = ok(
        &ph,
        Method::PUT,
        &format!("/asambleas/{r}/preguntas/{pid}/estado"),
        Some(json!({ "accion": "anular", "motivo": "enunciado equivocado" })),
        StatusCode::OK,
    )
    .await;

    assert_eq!(anulada["estado"], "anulada");
    let (s, v) = voto_rotulo(&ph, &ruta, 1, &si, "despues").await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::CONFLICT, &json!("conflicto_estado"))
    );
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn el_receso_exige_cerrar_las_preguntas_y_suspendida_no_se_vota(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let (r, _) = instalada_con_todos(&ph, json!({}), &[], &personas, &bienes).await;
    let (_, pid, _) = pregunta_abierta(&ph, &r).await;

    // Con una pregunta abierta no hay receso: los votos quedarían a medias.
    let (s, v) = transicion(&ph, &r, "suspender").await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::CONFLICT, &json!("conflicto"))
    );
    ok(
        &ph,
        Method::PUT,
        &format!("/asambleas/{r}/preguntas/{pid}/estado"),
        Some(json!({ "accion": "cerrar" })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(transicion(&ph, &r, "suspender").await.0, StatusCode::OK);

    // Suspendida no se abre ninguna pregunta.
    let p = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/preguntas"),
        Some(json!({ "enunciado": "¿Aprueba el informe?", "tipo": "si_no" })),
        StatusCode::CREATED,
    )
    .await;
    let (s, v) = ph
        .pedir(
            Method::PUT,
            &format!("/asambleas/{r}/preguntas/{}/estado", id(&p)),
            Some(json!({ "accion": "abrir" })),
        )
        .await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::CONFLICT, &json!("conflicto_estado")),
        "{v}"
    );

    assert_eq!(transicion(&ph, &r, "reanudar").await.0, StatusCode::OK);
    let (ruta, _, si) = pregunta_abierta(&ph, &r).await;
    assert_eq!(
        voto_rotulo(&ph, &ruta, 0, &si, "reanudada").await.0,
        StatusCode::CREATED
    );
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn una_reunion_cancelada_no_se_instala(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let r = en_registro(&ph).await;
    registrar_propietario(&ph, &r, &personas, &bienes, 0).await;
    registrar_propietario(&ph, &r, &personas, &bienes, 1).await;

    let (s, v) = transicion(&ph, &r, "cancelar").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["estado"], "cancelada");
    let (s, v) = transicion(&ph, &r, "instalar").await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::CONFLICT, &json!("conflicto_estado"))
    );
}

/// Petición de la papeleta virtual: el token en `X-Papeleta` es la credencial.
async fn papeleta(
    ph: &Ph,
    metodo: Method,
    ruta: &str,
    token: &str,
    clave: Option<&str>,
    cuerpo: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(metodo)
        .uri(format!("{}/papeleta{ruta}", ph.base))
        .header("x-papeleta", token);
    if let Some(c) = clave {
        req = req.header("idempotency-key", c);
    }
    let body = match cuerpo {
        Some(v) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let res = ph
        .api
        .router
        .clone()
        .oneshot(req.body(body).expect("petición"))
        .await
        .expect("router");
    let s = res.status();
    let b = to_bytes(res.into_body(), usize::MAX).await.expect("cuerpo");
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn el_asistente_vota_desde_su_papeleta_una_vez_y_solo_presente(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let (r, papeletas) = instalada_con_todos(&ph, json!({}), &[], &personas, &bienes).await;
    let (_, pid, si) = pregunta_abierta(&ph, &r).await;
    let token = &papeletas[0].1;
    let voto = json!({ "pregunta_id": pid, "opciones": [si] });

    let (s, v) = papeleta(
        &ph,
        Method::POST,
        "/votos",
        token,
        Some("web-1"),
        Some(voto.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["registrado"], true);
    // Reintento con la misma clave: el resultado original, sin votos nuevos.
    let (s, v) = papeleta(
        &ph,
        Method::POST,
        "/votos",
        token,
        Some("web-1"),
        Some(voto.clone()),
    )
    .await;
    assert_eq!(
        (s, &v["registrado"]),
        (StatusCode::CREATED, &json!(false)),
        "{v}"
    );
    let (s, v) = papeleta(
        &ph,
        Method::POST,
        "/votos",
        token,
        Some("web-2"),
        Some(voto.clone()),
    )
    .await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::CONFLICT, &json!("ya_voto"))
    );
    let (s, _) = papeleta(&ph, Method::POST, "/votos", token, None, Some(voto)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "sin Idempotency-Key");

    // Quien salió no vota hasta volver a ingresar (§9.7: solo asistentes presentes).
    let (_, pid2, si2) = pregunta_abierta(&ph, &r).await;
    let otra = json!({ "pregunta_id": pid2, "opciones": [si2] });
    let (asistente_ausente, ausente) = &papeletas[1];
    assert_eq!(
        papeleta(&ph, Method::POST, "/salida", ausente, None, None)
            .await
            .0,
        StatusCode::OK
    );
    let (s, v) = papeleta(
        &ph,
        Method::POST,
        "/votos",
        ausente,
        Some("web-3"),
        Some(otra.clone()),
    )
    .await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::FORBIDDEN, &json!("no_inscrito"))
    );
    let (s, v) = papeleta(&ph, Method::POST, "/salida", ausente, None, None).await;
    assert_eq!(s, StatusCode::CONFLICT, "ya había salido: {v}");

    // En una reunión presencial el reingreso lo registra la mesa, no la propia papeleta.
    let (s, v) = papeleta(&ph, Method::POST, "/ingreso", ausente, None, None).await;
    assert_eq!(
        (s, &v["error"]["codigo"]),
        (StatusCode::CONFLICT, &json!("conflicto"))
    );
    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/asistentes/{asistente_ausente}/reingreso"),
        None,
        StatusCode::OK,
    )
    .await;
    let (s, v) = papeleta(
        &ph,
        Method::POST,
        "/votos",
        ausente,
        Some("web-4"),
        Some(otra),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn la_asamblea_ordinaria_se_crea_con_su_orden_del_dia_estandar(pool: PgPool) {
    let (ph, _, _) = ph_con_bienes(pool, 2, "0.5").await;
    let fecha = (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339();
    let creada = ok(
        &ph,
        Method::POST,
        "/asambleas",
        Some(json!({
            "titulo": "Ordinaria", "tipo": "ordinaria", "modalidad": "presencial",
            "fecha_programada": fecha, "lugar": "Salón comunal"
        })),
        StatusCode::CREATED,
    )
    .await;
    let r = id(&creada);
    let detalle = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}"),
        None,
        StatusCode::OK,
    )
    .await;
    let puntos = detalle["puntos"].as_array().expect("puntos");
    assert_eq!(puntos.len(), 15);
    assert_eq!(puntos[0]["orden"], 1);
    assert_eq!(
        puntos[0]["titulo"],
        "Instalación de Asamblea y Registro de Propietarios"
    );

    let extraordinaria = ok(
        &ph,
        Method::POST,
        "/asambleas",
        Some(json!({
            "titulo": "Extraordinaria", "tipo": "extraordinaria", "modalidad": "presencial",
            "fecha_programada": fecha, "lugar": "Salón comunal"
        })),
        StatusCode::CREATED,
    )
    .await;
    let detalle = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{}", id(&extraordinaria)),
        None,
        StatusCode::OK,
    )
    .await;
    assert!(detalle["puntos"].as_array().expect("puntos").is_empty());
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn la_ordinaria_trae_las_preguntas_base_y_el_orden_se_cambia_arrastrando(pool: PgPool) {
    let (ph, _, _) = ph_con_bienes(pool, 2, "0.5").await;
    let fecha = (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339();
    let creada = ok(
        &ph,
        Method::POST,
        "/asambleas",
        Some(json!({
            "titulo": "Ordinaria", "tipo": "ordinaria", "modalidad": "presencial",
            "fecha_programada": fecha, "lugar": "Salón comunal"
        })),
        StatusCode::CREATED,
    )
    .await;
    let r = id(&creada);

    // Preguntas base, en orden y ligadas a su punto.
    let preguntas = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/preguntas"),
        None,
        StatusCode::OK,
    )
    .await;
    let enunciados: Vec<&str> = preguntas
        .as_array()
        .expect("preguntas")
        .iter()
        .map(|p| p["enunciado"].as_str().expect("enunciado"))
        .collect();
    assert_eq!(enunciados.len(), 3);
    assert_eq!(enunciados[0], "¿Aprueba el orden del día?");
    assert!(enunciados[1].starts_with("¿Aprueba los estados financieros del período "));
    assert!(enunciados[2].starts_with("¿Aprueba el presupuesto para el año "));
    assert!(preguntas[0]["punto_id"].is_string());

    // Arrastrar: la última pregunta pasa al primer lugar.
    let ids: Vec<String> = preguntas
        .as_array()
        .expect("preguntas")
        .iter()
        .map(id)
        .collect();
    let nuevo_orden = vec![ids[2].clone(), ids[0].clone(), ids[1].clone()];
    let reordenadas = ok(
        &ph,
        Method::PUT,
        &format!("/asambleas/{r}/preguntas/orden"),
        Some(json!({ "ids": nuevo_orden })),
        StatusCode::OK,
    )
    .await;
    let despues: Vec<String> = reordenadas
        .as_array()
        .expect("preguntas")
        .iter()
        .map(id)
        .collect();
    assert_eq!(despues, nuevo_orden);
    let persistido = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/preguntas"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        persistido
            .as_array()
            .expect("preguntas")
            .iter()
            .map(id)
            .collect::<Vec<_>>(),
        nuevo_orden,
        "el orden queda guardado"
    );

    // Lo mismo con el orden del día: el último punto pasa al principio.
    let detalle = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}"),
        None,
        StatusCode::OK,
    )
    .await;
    let mut puntos: Vec<String> = detalle["puntos"]
        .as_array()
        .expect("puntos")
        .iter()
        .map(id)
        .collect();
    let ultimo = puntos.pop().expect("hay puntos");
    puntos.insert(0, ultimo);
    let nuevos = ok(
        &ph,
        Method::PUT,
        &format!("/asambleas/{r}/puntos/orden"),
        Some(json!({ "ids": puntos })),
        StatusCode::OK,
    )
    .await;
    let nuevos = nuevos.as_array().expect("puntos");
    assert_eq!(nuevos.iter().map(id).collect::<Vec<_>>(), puntos);
    assert!(nuevos.iter().enumerate().all(|(i, p)| p["orden"] == i + 1));

    // Una lista incompleta es una validación fallida y no cambia nada.
    let (s, _) = ph
        .pedir(
            Method::PUT,
            &format!("/asambleas/{r}/puntos/orden"),
            Some(json!({ "ids": [puntos[0]] })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _) = ph
        .pedir(
            Method::PUT,
            &format!("/asambleas/{r}/preguntas/orden"),
            Some(json!({ "ids": [Uuid::now_v7()] })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn la_segunda_convocatoria_se_revisa_y_se_envia_con_la_fecha_y_el_lugar_elegidos(
    pool: PgPool,
) {
    let (ph, _, _) = ph_con_bienes(pool, 3, "0.3").await;
    let r = en_registro(&ph).await;

    let vista = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/segunda-convocatoria"),
        None,
        StatusCode::OK,
    )
    .await;
    let propuesta = &vista["propuesta"];
    assert_eq!(propuesta["lugar"], "Salón comunal");
    let propuesta_fecha: chrono::DateTime<chrono::Utc> = propuesta["fecha_programada"]
        .as_str()
        .expect("fecha")
        .parse()
        .expect("fecha RFC 3339");
    // Revisar no cambia nada: la primera sigue en registro.
    let primera = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(primera["reunion"]["estado"], "en_registro");

    // La fecha pasada se rechaza.
    let (s, _) = ph
        .pedir(
            Method::POST,
            &format!("/asambleas/{r}/segunda-convocatoria"),
            Some(json!({ "datos": {
                "fecha_programada": (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339(),
                "lugar": "Salón comunal"
            } })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    let nueva_fecha = propuesta_fecha + chrono::Duration::days(1);
    let c = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/segunda-convocatoria"),
        Some(json!({
            "whatsapp": false,
            "datos": {
                "fecha_programada": nueva_fecha.to_rfc3339(),
                "lugar": "Club house", "enlace_video": "https://meet.example/xyz"
            }
        })),
        StatusCode::CREATED,
    )
    .await;
    let segunda = &c["reunion"];
    assert_eq!(segunda["convocatoria"], "segunda");
    assert_eq!(segunda["lugar"], "Club house");
    assert_eq!(segunda["enlace_video"], "https://meet.example/xyz");
    let guardada: chrono::DateTime<chrono::Utc> = segunda["fecha_programada"]
        .as_str()
        .expect("fecha")
        .parse()
        .expect("fecha");
    assert_eq!(guardada, nueva_fecha);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn la_mesa_corrige_un_registro_adelantado_pendiente_antes_de_aprobarlo(pool: PgPool) {
    let (ph, bienes, _) = ph_con_bienes(pool, 2, "0.5").await;
    let r = mixta_convocada(&ph).await;
    let codigo = codigo_de_bien(&ph, &r, &bienes[0]).await;
    publica(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/autorregistro"),
        Some(solicitud_registro("B-0000", &codigo, "999999")),
    )
    .await;
    let lista = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/autorregistros"),
        None,
        StatusCode::OK,
    )
    .await;
    let id_fila = lista[0]["id"].as_str().expect("id").to_owned();
    let ruta = format!("/asambleas/{r}/autorregistros/{id_fila}");

    ok(
        &ph,
        Method::PATCH,
        &ruta,
        Some(json!({
            "nombre": "Ana María Pérez", "documento": "52123456",
            "telefono": "3109998877", "correo": null
        })),
        StatusCode::NO_CONTENT,
    )
    .await;
    let lista = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/autorregistros"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(lista[0]["nombre"], "Ana María Pérez");
    assert_eq!(lista[0]["documento"], "52123456");
    assert_eq!(lista[0]["telefono"], "573109998877");
    assert!(lista[0]["correo"].is_null());

    // Sin ningún medio de contacto no se guarda.
    let (s, _) = ph
        .pedir(
            Method::PATCH,
            &ruta,
            Some(json!({ "nombre": "Ana", "documento": "52123456" })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // Ya rechazado, no se corrige.
    ok(
        &ph,
        Method::POST,
        &format!("{ruta}/rechazar"),
        Some(json!({})),
        StatusCode::NO_CONTENT,
    )
    .await;
    let (s, _) = ph
        .pedir(
            Method::PATCH,
            &ruta,
            Some(json!({ "nombre": "Ana", "documento": "52123456", "telefono": "3109998877" })),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
}

/// Petición del enlace de recibido del correo: el token en `X-Recibo` es la credencial.
async fn recibo(ph: &Ph, metodo: Method, token: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(metodo)
        .uri(format!("{}/recibo-convocatoria", ph.base))
        .header("x-recibo", token)
        .body(Body::empty())
        .expect("petición");
    let res = ph.api.router.clone().oneshot(req).await.expect("respuesta");
    let estado = res.status();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.expect("cuerpo");
    (
        estado,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn el_correo_de_la_convocatoria_trae_un_enlace_que_prueba_el_recibido(pool: PgPool) {
    let (ph, _, _) = ph_con_bienes(pool, 2, "0.5").await;
    sqlx::query("UPDATE personas SET correo = 'p' || substr(md5(id::text), 1, 8) || '@ph.co'")
        .execute(&ph.api.duenio)
        .await
        .expect("correos");
    let fecha = (chrono::Utc::now() + chrono::Duration::days(20)).to_rfc3339();
    let r = ok(
        &ph,
        Method::POST,
        "/asambleas",
        Some(json!({
            "titulo": "Ordinaria", "tipo": "ordinaria", "modalidad": "presencial",
            "fecha_programada": fecha, "lugar": "Salón comunal"
        })),
        StatusCode::CREATED,
    )
    .await;
    let r = id(&r);
    let c = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/convocatoria"),
        Some(json!({ "whatsapp": false })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(c["envios_correo"], 2);

    let texto: String = sqlx::query_scalar(
        "SELECT payload->>'texto' FROM outbox
         WHERE canal = 'correo' AND payload->>'asunto' LIKE 'Convocatoria:%' ORDER BY id LIMIT 1",
    )
    .fetch_one(&ph.api.duenio)
    .await
    .expect("correo encolado");
    assert!(
        texto.contains(&format!("/recibido/{}#t=", ph.id)),
        "{texto}"
    );
    let token = texto
        .split("#t=")
        .nth(1)
        .and_then(|t| t.split_whitespace().next())
        .expect("token")
        .to_owned();

    // Abrir el enlace muestra la convocatoria y no confirma.
    let (s, v) = recibo(&ph, Method::GET, &token).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["titulo"], "Ordinaria");
    assert_eq!(v["reunion_id"], r.as_str());
    assert_eq!(v["acepta_registro"], true);
    assert_eq!(
        v["bienes"].as_array().map(Vec::len),
        Some(1),
        "solo el suyo"
    );
    assert_eq!(v["bienes"][0]["registro"], Value::Null);
    assert_eq!(v["recibido_en"], Value::Null);
    let constancias = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/convocatoria/constancias"),
        None,
        StatusCode::OK,
    )
    .await;
    assert!(constancias.as_array().expect("lista").iter().all(|c| {
        c["recibido_en"].is_null()
            && c["codigos_bienes"]
                .as_array()
                .is_some_and(|b| !b.is_empty())
    }));

    // El botón confirma, una sola vez.
    let (s, primera) = recibo(&ph, Method::POST, &token).await;
    assert_eq!(s, StatusCode::OK, "{primera}");
    assert!(primera["recibido_en"].is_string());
    let (_, segunda) = recibo(&ph, Method::POST, &token).await;
    assert_eq!(segunda["recibido_en"], primera["recibido_en"]);
    let constancias = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/convocatoria/constancias"),
        None,
        StatusCode::OK,
    )
    .await;
    let recibidas = constancias
        .as_array()
        .expect("lista")
        .iter()
        .filter(|c| c["recibido_en"].is_string())
        .count();
    assert_eq!(recibidas, 1);

    let (s, _) = recibo(&ph, Method::POST, "token-inventado").await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

/// Petición sin sesión a la página de registro de remotos: el código del inmueble va en el
/// cuerpo y es la credencial.
async fn publica(
    ph: &Ph,
    metodo: Method,
    ruta: &str,
    cuerpo: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(metodo)
        .uri(format!("{}{ruta}", ph.base));
    let body = match cuerpo {
        Some(c) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(c.to_string())
        }
        None => Body::empty(),
    };
    let res = ph
        .api
        .router
        .clone()
        .oneshot(req.body(body).expect("petición"))
        .await
        .expect("respuesta");
    let estado = res.status();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.expect("cuerpo");
    (
        estado,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Asamblea mixta convocada (sin abrir el registro) para `n` bienes con documento y correo.
async fn mixta_convocada(ph: &Ph) -> String {
    let fecha = (chrono::Utc::now() + chrono::Duration::days(20)).to_rfc3339();
    let r = ok(
        ph,
        Method::POST,
        "/asambleas",
        Some(json!({
            "titulo": "Asamblea mixta", "tipo": "ordinaria", "modalidad": "mixta",
            "fecha_programada": fecha, "lugar": "Salón comunal",
            "enlace_video": "https://meet.example/abc",
            "configuracion": { "max_bienes_apoderado": 2 }
        })),
        StatusCode::CREATED,
    )
    .await;
    let r = id(&r);
    ok(
        ph,
        Method::POST,
        &format!("/asambleas/{r}/convocatoria"),
        Some(json!({ "whatsapp": false })),
        StatusCode::OK,
    )
    .await;
    r
}

async fn codigo_de_bien(ph: &Ph, reunion: &str, bien: &str) -> String {
    sqlx::query_scalar(
        "SELECT codigo FROM codigos_registro WHERE reunion_id = $1::uuid AND bien_privado_id = $2::uuid",
    )
    .bind(reunion)
    .bind(bien)
    .fetch_one(&ph.api.duenio)
    .await
    .expect("código del bien")
}

fn solicitud_registro(codigo_bien: &str, codigo: &str, documento: &str) -> Value {
    json!({
        "codigo_bien": codigo_bien, "codigo": codigo, "nombre": "Ana Pérez",
        "documento": documento, "telefono": "3001234567", "correo": "ana@correo.co",
        "asistencia": "videollamada"
    })
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn el_remoto_se_registra_con_el_codigo_la_mesa_lo_valida_y_nada_sale_antes_de_abrir(
    pool: PgPool,
) {
    let (ph, bienes, _) = ph_con_bienes(pool, 3, "0.3333").await;
    sqlx::query("UPDATE personas SET documento = '9000' || right(nombre, 1) || '000'")
        .execute(&ph.api.duenio)
        .await
        .expect("documentos");
    let r = mixta_convocada(&ph).await;
    let codigo = codigo_de_bien(&ph, &r, &bienes[0]).await;
    assert_eq!(codigo.len(), 4);
    let outbox_antes: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
        .fetch_one(&ph.api.duenio)
        .await
        .expect("conteo");

    // La página pública muestra la asamblea sin sesión.
    let (s, ficha) = publica(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/registro-publico"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{ficha}");
    assert_eq!(ficha["modalidad"], "mixta");
    assert!(
        !ficha.to_string().contains("meet.example"),
        "el enlace de la videollamada no es público"
    );
    assert_eq!(ficha["acepta_registro"], true);

    // Con el código correcto queda pendiente; la respuesta no trae datos de nadie más.
    let ruta = format!("/asambleas/{r}/autorregistro");
    let (s, a) = publica(
        &ph,
        Method::POST,
        &ruta,
        Some(solicitud_registro("B-0000", &codigo, "90000000")),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{a}");
    assert_eq!(a["estado"], "pendiente");
    let outbox_despues: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
        .fetch_one(&ph.api.duenio)
        .await
        .expect("conteo");
    assert_eq!(
        outbox_despues, outbox_antes,
        "no sale ningún mensaje antes de validar"
    );

    // Un segundo registro del mismo inmueble es un conflicto.
    let (s, _) = publica(
        &ph,
        Method::POST,
        &ruta,
        Some(solicitud_registro("B-0000", &codigo, "123456")),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);

    // La mesa lo ve y lo aprueba.
    let lista = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/autorregistros"),
        None,
        StatusCode::OK,
    )
    .await;
    let fila = &lista.as_array().expect("lista")[0];
    assert_eq!(fila["codigo_bien"], "B-0000");
    assert_eq!(fila["documento_coincide"], true);
    assert_eq!(fila["asistencia"], "videollamada");
    assert!(
        fila["representante_documento"]
            .as_str()
            .is_some_and(|d| d.starts_with("****")),
        "el documento del padrón sale enmascarado"
    );
    let reg = ok(
        &ph,
        Method::POST,
        &format!(
            "/asambleas/{r}/autorregistros/{}/aprobar",
            fila["id"].as_str().expect("id")
        ),
        Some(json!({})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(reg["asistente"]["presente"], false);

    // Con la asamblea solo convocada todavía no salió la confirmación de WhatsApp.
    let confirmaciones: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outbox WHERE payload::text LIKE '%confirmar_asistencia%'",
    )
    .fetch_one(&ph.api.duenio)
    .await
    .expect("conteo");
    assert_eq!(confirmaciones, 0);
    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/transiciones"),
        Some(json!({ "accion": "abrir_registro" })),
        StatusCode::OK,
    )
    .await;
    let confirmaciones: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outbox WHERE payload::text LIKE '%confirmar_asistencia%'",
    )
    .fetch_one(&ph.api.duenio)
    .await
    .expect("conteo");
    assert_eq!(
        confirmaciones, 1,
        "al abrir el registro sale la confirmación"
    );

    // Quien se registró consulta su estado y recibe la papeleta para entrar.
    let (s, e) = publica(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/autorregistro/estado"),
        Some(json!({ "codigo_bien": "B-0000", "codigo": codigo })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{e}");
    assert_eq!(e["estado"], "aprobado");
    let token = e["token_papeleta"].as_str().expect("token").to_owned();

    // La administración cambia el enlace con la asamblea en curso; la persona solo lo ve, y ya
    // actualizado, cuando registra su ingreso.
    let ruta = format!("/asambleas/{r}/enlace-video");
    ok(
        &ph,
        Method::PUT,
        &ruta,
        Some(json!({ "enlace_video": "https://meet.example/nuevo" })),
        StatusCode::OK,
    )
    .await;
    let (s, _) = ph
        .pedir(
            Method::PUT,
            &ruta,
            Some(json!({ "enlace_video": "no es un enlace" })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let papeleta = async |metodo: Method, ruta: &str| -> Value {
        let req = Request::builder()
            .method(metodo)
            .uri(format!("{}/papeleta{ruta}", ph.base))
            .header("x-papeleta", &token)
            .body(Body::empty())
            .expect("petición");
        let res = ph.api.router.clone().oneshot(req).await.expect("respuesta");
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = to_bytes(res.into_body(), usize::MAX).await.expect("cuerpo");
        serde_json::from_slice(&bytes).expect("json")
    };
    assert_eq!(
        papeleta(Method::GET, "").await["reunion"]["enlace_video"],
        Value::Null
    );
    papeleta(Method::POST, "/ingreso").await;
    assert_eq!(
        papeleta(Method::GET, "").await["reunion"]["enlace_video"],
        "https://meet.example/nuevo"
    );
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn tres_codigos_malos_bloquean_el_inmueble_aunque_la_peticion_responda_error(pool: PgPool) {
    let (ph, bienes, _) = ph_con_bienes(pool, 2, "0.5").await;
    let r = mixta_convocada(&ph).await;
    let bueno = codigo_de_bien(&ph, &r, &bienes[0]).await;
    let malo = if bueno == "0000" { "1111" } else { "0000" };
    let ruta = format!("/asambleas/{r}/autorregistro");

    let (s, e1) = publica(
        &ph,
        Method::POST,
        &ruta,
        Some(solicitud_registro("B-0000", malo, "123456")),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e1}");
    let (_, e2) = publica(
        &ph,
        Method::POST,
        &ruta,
        Some(solicitud_registro("NO-EXISTE", &bueno, "123456")),
    )
    .await;
    assert_eq!(
        e1["error"]["mensaje"], e2["error"]["mensaje"],
        "no revela cuál falló"
    );
    publica(
        &ph,
        Method::POST,
        &ruta,
        Some(solicitud_registro("B-0000", malo, "123456")),
    )
    .await;
    let (s, v) = publica(
        &ph,
        Method::POST,
        &ruta,
        Some(solicitud_registro("B-0000", malo, "123456")),
    )
    .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    assert_eq!(v["error"]["codigo"], "demasiados_intentos");

    // Los fallos persistieron: ni el código correcto entra durante el bloqueo.
    let (s, _) = publica(
        &ph,
        Method::POST,
        &ruta,
        Some(solicitud_registro("B-0000", &bueno, "123456")),
    )
    .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    let bloqueado: bool = sqlx::query_scalar(
        "SELECT bloqueado_hasta > now() FROM codigos_registro WHERE reunion_id = $1::uuid AND bien_privado_id = $2::uuid",
    )
    .bind(&r)
    .bind(&bienes[0])
    .fetch_one(&ph.api.duenio)
    .await
    .expect("fila");
    assert!(bloqueado);
    // El otro inmueble sigue libre.
    let otro = codigo_de_bien(&ph, &r, &bienes[1]).await;
    let (s, _) = publica(
        &ph,
        Method::POST,
        &ruta,
        Some(solicitud_registro("B-0001", &otro, "123456")),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn rechazar_libera_el_inmueble_y_la_hoja_de_codigos_sale_en_pdf(pool: PgPool) {
    let (ph, bienes, _) = ph_con_bienes(pool, 2, "0.5").await;
    let r = mixta_convocada(&ph).await;
    let codigo = codigo_de_bien(&ph, &r, &bienes[0]).await;
    let ruta = format!("/asambleas/{r}/autorregistro");
    publica(
        &ph,
        Method::POST,
        &ruta,
        Some(solicitud_registro("B-0000", &codigo, "999999")),
    )
    .await;
    let lista = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/autorregistros"),
        None,
        StatusCode::OK,
    )
    .await;
    let id_fila = lista[0]["id"].as_str().expect("id").to_owned();
    assert_eq!(lista[0]["documento_coincide"], false);
    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/autorregistros/{id_fila}/rechazar"),
        Some(json!({ "motivo": "No es el propietario" })),
        StatusCode::NO_CONTENT,
    )
    .await;
    let (s, _) = ph
        .pedir(
            Method::POST,
            &format!("/asambleas/{r}/autorregistros/{id_fila}/rechazar"),
            Some(json!({})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "lo resuelto no cambia");
    let (s, e) = publica(
        &ph,
        Method::POST,
        &format!("{ruta}/estado"),
        Some(json!({ "codigo_bien": "B-0000", "codigo": codigo })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(e["estado"], "rechazado");
    assert_eq!(e["motivo"], "No es el propietario");
    let (s, _) = publica(
        &ph,
        Method::POST,
        &ruta,
        Some(solicitud_registro("B-0000", &codigo, "999999")),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "el inmueble quedó libre");

    let hoja = format!("{}/asambleas/{r}/codigos-registro/hoja", ph.base);
    let (s, tipo, pdf) = ph.api.descargar(&hoja, &ph.admin).await;
    assert_eq!((s, tipo.as_str()), (StatusCode::OK, "application/pdf"));
    assert!(pdf.starts_with(b"%PDF-"));

    let n = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/codigos-registro/regenerar"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(n["bienes"], 2);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn en_una_presencial_el_registro_adelantado_no_cuenta_hasta_que_la_mesa_aprueba_en_la_sala(
    pool: PgPool,
) {
    let (ph, bienes, _) = ph_con_bienes(pool, 3, "0.3333").await;
    sqlx::query("UPDATE personas SET documento = '9000' || right(nombre, 1) || '000'")
        .execute(&ph.api.duenio)
        .await
        .expect("documentos");
    let r = en_registro_con(&ph, json!({}), &[]).await;
    let codigo = codigo_de_bien(&ph, &r, &bienes[0]).await;

    // La página pública sirve también a las presenciales.
    let (s, ficha) = publica(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/registro-publico"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{ficha}");
    assert_eq!(ficha["modalidad"], "presencial");
    assert_eq!(ficha["acepta_registro"], true);

    let (s, a) = publica(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/autorregistro"),
        Some(solicitud_registro("B-0000", &codigo, "90000000")),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{a}");
    let quorum = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/quorum"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        quorum["unidades_presentes"], 0,
        "pendiente no cuenta: {quorum}"
    );

    // La búsqueda del padrón de la mesa muestra el registro adelantado de ese bien.
    let busqueda = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/mesa?texto=B-0000"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        busqueda[0]["autorregistro_pendiente_nombre"], "Ana Pérez",
        "{busqueda}"
    );
    assert!(busqueda[0]["autorregistro_pendiente_id"].is_string());

    // La mesa aprueba con la persona presente: queda en la sala y cuenta de una vez.
    let lista = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/autorregistros"),
        None,
        StatusCode::OK,
    )
    .await;
    let reg = ok(
        &ph,
        Method::POST,
        &format!(
            "/asambleas/{r}/autorregistros/{}/aprobar",
            lista[0]["id"].as_str().expect("id")
        ),
        Some(json!({})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(reg["asistente"]["presente"], true, "{reg}");
    let quorum = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/quorum"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(quorum["unidades_presentes"], 1, "{quorum}");
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn una_virtual_no_admite_aprobar_en_la_sala_y_el_modulo_se_exige(pool: PgPool) {
    let (ph, bienes, _) = ph_con_bienes(pool, 3, "0.3333").await;
    let fecha = (chrono::Utc::now() + chrono::Duration::days(20)).to_rfc3339();
    let virtual_ = id(&ok(
        &ph,
        Method::POST,
        "/asambleas",
        Some(json!({
            "titulo": "Asamblea virtual", "tipo": "ordinaria", "modalidad": "virtual",
            "fecha_programada": fecha, "enlace_video": "https://meet.example/abc",
            "configuracion": {}
        })),
        StatusCode::CREATED,
    )
    .await);
    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{virtual_}/convocatoria"),
        Some(json!({ "whatsapp": false })),
        StatusCode::OK,
    )
    .await;
    let codigo = codigo_de_bien(&ph, &virtual_, &bienes[0]).await;
    publica(
        &ph,
        Method::POST,
        &format!("/asambleas/{virtual_}/autorregistro"),
        Some(solicitud_registro("B-0000", &codigo, "999999")),
    )
    .await;
    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{virtual_}/transiciones"),
        Some(json!({ "accion": "abrir_registro" })),
        StatusCode::OK,
    )
    .await;
    let lista = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{virtual_}/autorregistros"),
        None,
        StatusCode::OK,
    )
    .await;
    let (s, _) = ph
        .pedir(
            Method::POST,
            &format!(
                "/asambleas/{virtual_}/autorregistros/{}/aprobar",
                lista[0]["id"].as_str().expect("id")
            ),
            Some(json!({ "en_sala": true })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    let (s, _) = ph
        .pedir(
            Method::GET,
            &format!("/asambleas/{}/autorregistros", Uuid::now_v7()),
            None,
        )
        .await;
    assert_ne!(s, StatusCode::OK);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn con_el_registro_cerrado_solo_entra_quien_la_mesa_autoriza_como_tardio(pool: PgPool) {
    let (ph, bienes, personas) = ph_con_bienes(pool, 3, "0.3").await;
    let r = en_registro(&ph).await;
    let (primero, _) = registrar_propietario(&ph, &r, &personas, &bienes, 0).await;

    // Quien preside cierra el registro: la reunión lo informa.
    let cerrada = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/transiciones"),
        Some(json!({ "accion": "cerrar_registro" })),
        StatusCode::OK,
    )
    .await;
    assert!(cerrada["registro_cerrado_en"].is_string(), "{cerrada}");
    let (s, v) = transicion(&ph, &r, "cerrar_registro").await;
    assert_eq!(s, StatusCode::CONFLICT, "ya estaba cerrado: {v}");

    // Sin autorización nadie nuevo entra …
    let cuerpo = json!({ "persona_id": personas[1], "bienes_propios": [bienes[1]] });
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!("/asambleas/{r}/asistentes"),
            Some(cuerpo),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(v["error"]["codigo"], "conflicto");

    // … ni con una autorización que no diga quién autoriza …
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!("/asambleas/{r}/asistentes"),
            Some(json!({
                "persona_id": personas[1], "bienes_propios": [bienes[1]],
                "autorizacion_tardio": { "autorizado_por": "  " }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");

    // … y con ella queda marcado como tardío, con el nombre de quien lo autorizó.
    let v = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/asistentes"),
        Some(json!({
            "persona_id": personas[1], "bienes_propios": [bienes[1]],
            "autorizacion_tardio": { "autorizado_por": "Ana Ruiz", "comentario": "Venía en camino" }
        })),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(v["asistente"]["presente"], true);
    assert!(v["asistente"]["tardio_en"].is_string(), "{v}");
    let v_tardio = v["asistente"]["id"].clone();
    let lista = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/asistentes"),
        None,
        StatusCode::OK,
    )
    .await;
    let por_id = |id_asistente: &str| {
        lista
            .as_array()
            .expect("lista")
            .iter()
            .find(|a| a["id"] == id_asistente)
            .cloned()
            .expect("asistente")
    };
    assert!(por_id(&primero)["tardio_en"].is_null());
    let tardio = por_id(&id(&v["asistente"]));
    assert_eq!(tardio["tardio_aprobado_por"], "Ana Ruiz", "{tardio}");
    assert_eq!(tardio["tardio_comentario"], "Venía en camino");

    // A quien ya es asistente no se le agregan bienes, ni con autorización.
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!("/asambleas/{r}/asistentes/{primero}/poderes"),
            Some(json!({ "bien_privado_id": bienes[2] })),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!("/asambleas/{r}/asistentes"),
            Some(json!({
                "persona_id": personas[0], "autorizacion_tardio": { "autorizado_por": "Ana Ruiz" },
                "poderes": [{ "bien_privado_id": bienes[2] }]
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");

    // El registro sigue cerrado para los demás hasta que se reabra.
    let (s, _) = ph
        .pedir(
            Method::POST,
            &format!("/asambleas/{r}/asistentes"),
            Some(json!({ "persona_id": personas[2], "bienes_propios": [bienes[2]] })),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    // Reabrir exige decir quién lo autoriza: la mesa no autoriza a su nombre.
    let (s, v) = transicion(&ph, &r, "reabrir_registro").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert_eq!(v["error"]["codigo"], "validacion");
    let abierta = ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/transiciones"),
        Some(json!({
            "accion": "reabrir_registro",
            "autorizacion": { "autorizado_por": "Luis Mora, administrador" }
        })),
        StatusCode::OK,
    )
    .await;
    assert!(abierta["registro_cerrado_en"].is_null());
    let historial = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/autorizaciones-registro"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(historial.as_array().map(Vec::len), Some(2), "{historial}");
    assert_eq!(historial[0]["autorizado_por"], "Luis Mora, administrador");
    assert!(historial[0]["asistente_id"].is_null());
    assert_eq!(historial[1]["asistente_id"], v_tardio);
    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/asistentes"),
        Some(json!({ "persona_id": personas[2], "bienes_propios": [bienes[2]] })),
        StatusCode::CREATED,
    )
    .await;
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn los_videos_de_la_proyeccion_se_suben_se_definen_por_url_y_se_descargan(pool: PgPool) {
    let (ph, _bienes, _personas) = ph_con_bienes(pool, 3, "0.3").await;
    let r = en_registro(&ph).await;
    let ruta = format!("{}/asambleas/{r}/videos", ph.base);
    let mp4 = [&[0u8, 0, 0, 0x18][..], b"ftypisom", &[0; 32][..]].concat();

    // Un MP4 se sube con el cuerpo tal cual; un PDF disfrazado de video no pasa.
    let (s, v) = ph
        .api
        .subir(
            &format!("{ruta}?titulo=Bienvenida&nombre=bienvenida.mp4"),
            &ph.admin,
            mp4.clone(),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(
        (v["origen"].as_str(), v["orden"].as_u64()),
        (Some("archivo"), Some(1))
    );
    let enlace = v["url"].as_str().expect("url").to_owned();
    let (s, v) = ph
        .api
        .subir(
            &format!("{ruta}?titulo=Falso&nombre=falso.mp4"),
            &ph.admin,
            b"%PDF-1.7\nno es un video".to_vec(),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");

    // Una URL definida: solo http(s).
    ok(
        &ph,
        Method::POST,
        &format!("/asambleas/{r}/videos/url"),
        Some(json!({ "titulo": "Cómo votar", "url": "https://medios.ph.co/votar.mp4" })),
        StatusCode::CREATED,
    )
    .await;
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!("/asambleas/{r}/videos/url"),
            Some(json!({ "titulo": "Malo", "url": "javascript:alert(1)" })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");

    // La lista sale en orden, con el enlace firmado del archivo y la URL tal cual.
    let lista = ok(
        &ph,
        Method::GET,
        &format!("/asambleas/{r}/videos"),
        None,
        StatusCode::OK,
    )
    .await;
    let lista = lista.as_array().expect("lista");
    assert_eq!(lista.len(), 2);
    assert_eq!(lista[0]["tamano_bytes"], mp4.len());
    assert_eq!(lista[1]["url"], "https://medios.ph.co/votar.mp4");

    // El enlace firmado descarga el video con su tipo.
    let ruta_descarga = enlace
        .strip_prefix(comun::URL_PUBLICA)
        .expect("el enlace es de la API");
    let (estado, tipo, bytes) = ph.api.descargar(ruta_descarga, &ph.admin).await;
    assert_eq!(estado, StatusCode::OK);
    assert_eq!(tipo, "video/mp4");
    assert_eq!(bytes, mp4);

    // Quitar uno libera su lugar; quitarlo otra vez da 404.
    let ruta_url = format!("/asambleas/{r}/videos/{}", id(&lista[1]));
    let (s, _) = ph.pedir(Method::DELETE, &ruta_url, None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _) = ph.pedir(Method::DELETE, &ruta_url, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}
