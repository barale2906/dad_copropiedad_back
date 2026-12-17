//! Reversión de las importaciones de bienes privados (ADR 0026) sobre el router real y
//! PostgreSQL: deshacer una carga, no tocar lo que ya existía y negarse cuando algo la usa.

use crate::comun;

use axum::http::{Method, StatusCode};
use comun::{MIGRACIONES, Ph, ph};
use serde_json::{Value, json};
use sqlx::PgPool;

const PLANILLA: &str = "agrupacion;numero;tipo;coeficiente;propietario;documento;porcentaje\n\
T1;101;apartamento;60 %;Ana Prueba;1001;50\n\
T1;101;;;Luis Prueba;1002;50\n\
T1;102;apartamento;40 %;Marta Prueba;1003;\n";

/// Sube y confirma la planilla; devuelve la importación aplicada.
async fn cargar(ph: &Ph, planilla: &str) -> Value {
    let ruta = format!(
        "{}/importaciones/bienes-privados?nombre=bienes.csv",
        ph.base
    );
    let (s, v) = ph
        .api
        .subir(&ruta, &ph.admin, planilla.as_bytes().to_vec())
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["importacion"]["estado"], "validada", "{v}");
    let id = v["importacion"]["id"].as_str().expect("id").to_owned();
    let (s, aplicada) = ph
        .pedir(
            Method::POST,
            &format!("/importaciones/{id}/confirmar"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{aplicada}");
    aplicada
}

fn reversion(carga: &Value) -> String {
    format!(
        "/importaciones/{}/reversion",
        carga["id"].as_str().expect("id")
    )
}

async fn revertir(ph: &Ph, carga: &Value) -> (StatusCode, Value) {
    ph.pedir(
        Method::POST,
        &reversion(carga),
        Some(json!({ "motivo": "Archivo equivocado" })),
    )
    .await
}

async fn cuantos(pool: &PgPool, tabla: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {tabla}")))
        .fetch_one(pool)
        .await
        .expect("conteo")
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn revertir_borra_todo_lo_cargado_y_permite_cargarlo_de_nuevo(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    let carga = cargar(&ph, PLANILLA).await;

    let (s, lista) = ph.pedir(Method::GET, "/importaciones", None).await;
    assert_eq!(s, StatusCode::OK, "{lista}");
    assert_eq!(lista["datos"][0]["id"], carga["id"]);

    let (s, revision) = ph.pedir(Method::GET, &reversion(&carga), None).await;
    assert_eq!(s, StatusCode::OK, "{revision}");
    assert_eq!(revision["impedimento"], Value::Null, "{revision}");
    assert_eq!(
        revision["registros"],
        json!({ "bienes_privados": 2, "personas": 3, "titulares": 3, "agrupaciones": 1,
                "cuadros": 1, "editados": 0 })
    );

    let (s, v) = revertir(&ph, &carga).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["estado"], "revertida");
    assert_eq!(v["motivo_reversion"], "Archivo equivocado");
    for tabla in [
        "bienes_privados",
        "personas",
        "titularidades",
        "agrupaciones",
        "cuadros_coeficientes",
        "coeficientes_bien_privado",
    ] {
        assert_eq!(cuantos(&pool, tabla).await, 0, "{tabla}");
    }

    // No se revierte dos veces ni se vuelve a confirmar la misma carga.
    let (s, v) = revertir(&ph, &carga).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!(
                "/importaciones/{}/confirmar",
                carga["id"].as_str().expect("id")
            ),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");

    // El mismo archivo vuelve a cargar completo.
    let otra = cargar(&ph, PLANILLA).await;
    assert_eq!(otra["resumen"]["bienes_privados"], 2);
    assert_eq!(otra["resumen"]["personas_nuevas"], 3);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn revertir_no_toca_lo_que_existia_antes(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    let cuenta = ph.api.registrar("duena").await;
    let casa = ph
        .crear_bien(json!({ "tipo": "casa", "numero": "12" }))
        .await;
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!(
                "/bienes-privados/{}/titulares",
                casa["id"].as_str().expect("id")
            ),
            Some(json!({ "titulares": [{
                "persona": { "nombre": "Ana Prueba", "documento": "1001", "cuenta_id": cuenta },
                "porcentaje": "100"
            }]})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let vigentes = "asignaciones_rol WHERE origen = 'propiedad' \
                    AND (vigente_hasta IS NULL OR vigente_hasta > now())";
    assert_eq!(cuantos(&pool, vigentes).await, 1);

    // La carga reutiliza a Ana (mismo documento) y le deriva otro rol de propietaria.
    let carga = cargar(&ph, PLANILLA).await;
    assert_eq!(carga["resumen"]["personas_nuevas"], 2);
    assert_eq!(cuantos(&pool, vigentes).await, 2);

    let (s, v) = revertir(&ph, &carga).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(cuantos(&pool, "bienes_privados").await, 1);
    assert_eq!(cuantos(&pool, "personas").await, 1);
    assert_eq!(cuantos(&pool, "titularidades").await, 1);
    assert_eq!(cuantos(&pool, vigentes).await, 1);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn con_el_cuadro_activado_no_se_revierte(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    let carga = cargar(&ph, PLANILLA).await;
    let cuadro = carga["resumen"]["cuadro_borrador_id"]
        .as_str()
        .expect("borrador");
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!("/cuadros-coeficientes/{cuadro}/activar"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");

    let (_, revision) = ph.pedir(Method::GET, &reversion(&carga), None).await;
    assert_eq!(revision["impedimento"], "con_dependencias", "{revision}");
    assert_eq!(
        revision["dependencias"],
        json!([{ "concepto": "cuadro_activado", "cantidad": 1 }])
    );
    let (s, v) = revertir(&ph, &carga).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(cuantos(&pool, "bienes_privados").await, 2);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn con_un_titular_agregado_despues_no_se_revierte(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    let carga = cargar(&ph, PLANILLA).await;
    let (_, bienes) = ph.pedir(Method::GET, "/bienes-privados?q=102", None).await;
    let bien = bienes["datos"][0]["id"].as_str().expect("id");
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!("/bienes-privados/{bien}/transferencias"),
            Some(json!({ "titulares": [{
                "persona": { "nombre": "Comprador", "documento": "9001" }, "porcentaje": "100"
            }]})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");

    let (_, revision) = ph.pedir(Method::GET, &reversion(&carga), None).await;
    assert_eq!(
        revision["dependencias"],
        json!([{ "concepto": "titularidades", "cantidad": 1 }]),
        "{revision}"
    );
    let (s, v) = revertir(&ph, &carga).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(cuantos(&pool, "bienes_privados").await, 2);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn la_reversion_exige_motivo_y_una_carga_existente(pool: PgPool) {
    let ph = ph(pool).await;
    let carga = cargar(&ph, PLANILLA).await;
    let (s, v) = ph
        .pedir(
            Method::POST,
            &reversion(&carga),
            Some(json!({ "motivo": "  " })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    let (s, v) = ph
        .pedir(
            Method::GET,
            "/importaciones/01900000-0000-7000-8000-000000000000/reversion",
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn una_carga_sin_registro_de_lo_creado_no_se_revierte(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    let carga = cargar(&ph, PLANILLA).await;
    // Así quedaron las cargas aplicadas antes de anotar lo creado.
    sqlx::query("DELETE FROM importacion_registros")
        .execute(&pool)
        .await
        .expect("registros");

    let (_, revision) = ph.pedir(Method::GET, &reversion(&carga), None).await;
    assert_eq!(revision["impedimento"], "sin_registro", "{revision}");
    let (s, v) = revertir(&ph, &carga).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(cuantos(&pool, "bienes_privados").await, 2);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn con_una_persona_creada_que_ya_tiene_cuenta_no_se_revierte(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    let carga = cargar(&ph, PLANILLA).await;
    let cuenta = ph.api.registrar("marta").await;
    sqlx::query("UPDATE personas SET cuenta_id = $1::uuid WHERE nombre = 'Marta Prueba'")
        .bind(cuenta)
        .execute(&pool)
        .await
        .expect("vínculo con la cuenta");

    let (_, revision) = ph.pedir(Method::GET, &reversion(&carga), None).await;
    assert_eq!(
        revision["dependencias"],
        json!([{ "concepto": "personas_con_cuenta", "cantidad": 1 }]),
        "{revision}"
    );
    let (s, v) = revertir(&ph, &carga).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(cuantos(&pool, "personas").await, 3);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn sin_permiso_de_importar_no_se_consulta_ni_se_revierte(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    let carga = cargar(&ph, PLANILLA).await;
    ph.bien_con_dueno().await;
    let dueno = ph.api.token("dueno").await;
    let ver = reversion(&carga);

    for (metodo, ruta, cuerpo) in [
        (Method::GET, "/importaciones", None),
        (Method::GET, ver.as_str(), None),
        (Method::POST, ver.as_str(), Some(json!({ "motivo": "x" }))),
    ] {
        let uri = format!("{}{ruta}", ph.base);
        let (s, v) = ph.api.pedir(metodo, &uri, Some(&dueno), cuerpo).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{ruta}: {v}");
        assert_eq!(v["error"]["codigo"], "sin_permiso", "{ruta}: {v}");
    }
    assert_eq!(cuantos(&pool, "bienes_privados").await, 3);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn otra_copropiedad_no_ve_ni_revierte_la_carga(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    let carga = cargar(&ph, PLANILLA).await;
    let admin_id = ph.api.registrar("vecino").await;
    let (s, v) = ph
        .api
        .pedir(
            Method::POST,
            "/api/v1/plataforma/copropiedades",
            Some(&ph.root),
            Some(json!({
                "nombre": "Conjunto Vecino",
                "administrador_cuenta_id": admin_id,
                "tipo": "residencial",
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let vecina = v["id"].as_str().expect("id").to_owned();
    let vecino = ph.api.token("vecino").await;
    let base = format!("/api/v1/copropiedades/{vecina}");

    let (s, lista) = ph
        .api
        .pedir(
            Method::GET,
            &format!("{base}/importaciones"),
            Some(&vecino),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{lista}");
    assert_eq!(lista["datos"], json!([]));
    let uri = format!("{base}{}", reversion(&carga));
    let (s, v) = ph.api.pedir(Method::GET, &uri, Some(&vecino), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
    let (s, v) = ph
        .api
        .pedir(
            Method::POST,
            &uri,
            Some(&vecino),
            Some(json!({ "motivo": "x" })),
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");

    // La función borra con privilegios del dueño: debe limitarse por sí misma al tenant.
    let mut tx = ph.api.app.begin().await.expect("transacción");
    sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
        .bind(&vecina)
        .execute(&mut *tx)
        .await
        .expect("tenant");
    let resultado: String =
        sqlx::query_scalar("SELECT revertir_importacion($1::uuid, NULL, 'x', now())")
            .bind(carga["id"].as_str().expect("id"))
            .fetch_one(&mut *tx)
            .await
            .expect("función");
    tx.commit().await.expect("confirmar");
    assert_eq!(resultado, "no_aplicada");
    assert_eq!(cuantos(&pool, "bienes_privados").await, 2);
}

// ---------------------------------------------------------------------------------------------
// Censo (ADR 0027)
// ---------------------------------------------------------------------------------------------

const CENSO: &str = "codigo;nombre;documento;telefono;correo;propietario;porcentaje;residente;calidad;principal\n\
101;Ana Dueña;52123456;573001112233;otro@correo.co;si;;si;;si\n\
101;Sara Dueña;1002003004;;;no;;si;familiar;\n\
102;Luis Dueño;79123456;573007654321;luis@correo.co;si;;no;;\n\
102;Marta Inquilina;1033000111;573009998877;;no;;si;arrendatario;si\n";

async fn subir_censo(ph: &Ph, planilla: &str) -> Value {
    let ruta = format!("{}/importaciones/censo?nombre=censo.csv", ph.base);
    let (s, v) = ph
        .api
        .subir(&ruta, &ph.admin, planilla.as_bytes().to_vec())
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    v
}

async fn confirmar_censo(ph: &Ph, vista: &Value) -> (StatusCode, Value) {
    let id = vista["importacion"]["id"].as_str().expect("id");
    ph.pedir(
        Method::POST,
        &format!("/importaciones/censo/{id}/confirmar"),
        None,
    )
    .await
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn el_censo_registra_duenos_residentes_y_principal(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    let (bien101, _) = ph.bien_con_dueno().await;
    let bien102 = ph
        .crear_bien(json!({ "tipo": "apartamento", "numero": "102" }))
        .await;
    let bien102 = bien102["id"].as_str().expect("id");

    let vista = subir_censo(&ph, CENSO).await;
    assert_eq!(vista["importacion"]["estado"], "validada", "{vista}");
    assert_eq!(vista["importacion"]["resumen"]["titulares"], 1);
    assert_eq!(vista["importacion"]["resumen"]["residentes"], 3);
    assert_eq!(vista["filas"][0]["principal"], true, "{vista}");
    assert_eq!(cuantos(&pool, "residencias").await, 0, "solo vista previa");

    let (s, aplicada) = confirmar_censo(&ph, &vista).await;
    assert_eq!(s, StatusCode::OK, "{aplicada}");
    assert_eq!(aplicada["resumen"]["personas_nuevas"], 3, "{aplicada}");

    // El dueño que ya existía conserva su correo y gana el teléfono que le faltaba.
    let (s, contactos) = ph.pedir(Method::GET, "/titulares", None).await;
    assert_eq!(s, StatusCode::OK, "{contactos}");
    let de = |bien: &str| {
        contactos
            .as_array()
            .expect("lista")
            .iter()
            .find(|c| c["bien_privado_id"] == bien)
            .cloned()
            .expect("titular")
    };
    assert_eq!(de(&bien101)["telefono"], "573001112233");
    assert_eq!(de(&bien101)["correo"], "dueno@correo.co");
    assert_eq!(de(bien102)["nombre"], "Luis Dueño");

    let (_, residencias) = ph.pedir(Method::GET, "/residencias", None).await;
    let principales: Vec<&str> = residencias
        .as_array()
        .expect("lista")
        .iter()
        .filter(|r| r["es_responsable"] == true)
        .filter_map(|r| r["persona"]["nombre"].as_str())
        .collect();
    assert_eq!(principales.len(), 2, "{residencias}");
    assert!(principales.contains(&"Marta Inquilina"), "{residencias}");

    // Repetir la carga no duplica nada.
    let otra = subir_censo(&ph, CENSO).await;
    assert_eq!(otra["importacion"]["estado"], "validada", "{otra}");
    assert_eq!(otra["importacion"]["resumen"]["residentes"], 0);
    let (s, v) = confirmar_censo(&ph, &otra).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(cuantos(&pool, "residencias").await, 3);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn el_censo_con_errores_no_se_puede_confirmar(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    ph.bien_con_dueno().await;
    let vista = subir_censo(
        &ph,
        "codigo;nombre;documento;propietario;residente;calidad\n\
         101;Otro Dueño;555;si;no;\n\
         999;Eva;333;no;si;familiar\n",
    )
    .await;
    assert_eq!(vista["importacion"]["estado"], "con_errores", "{vista}");
    let columnas: Vec<&str> = vista["importacion"]["errores"]
        .as_array()
        .expect("errores")
        .iter()
        .filter_map(|e| e["columna"].as_str())
        .collect();
    assert_eq!(columnas, ["propietario", "codigo"], "{vista}");
    let (s, v) = confirmar_censo(&ph, &vista).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(cuantos(&pool, "personas").await, 1);
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn los_contactos_de_titulares_exigen_su_permiso(pool: PgPool) {
    let ph = ph(pool).await;
    ph.bien_con_dueno().await;
    let dueno = ph.api.token("dueno").await;
    let (s, v) = ph
        .api
        .pedir(
            Method::GET,
            &format!("{}/titulares", ph.base),
            Some(&dueno),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{v}");
}

async fn tarjeta(ph: &Ph, persona: &str, numero: &str) -> (StatusCode, Value) {
    ph.pedir(
        Method::POST,
        "/credenciales",
        Some(json!({ "titular": { "persona_id": persona }, "tipo": "tarjeta_rfid", "valor": numero })),
    )
    .await
}

async fn estado_de_la_credencial(ph: &Ph, persona: &str) -> Value {
    let (s, v) = ph
        .pedir(
            Method::GET,
            &format!("/credenciales?persona_id={persona}"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v[0]["estado"].clone()
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn salir_del_censo_revoca_las_credenciales_de_acceso(pool: PgPool) {
    let ph = ph(pool).await;
    ph.habilitar("control_acceso").await;
    let (bien, dueno) = ph.bien_con_dueno().await;
    let (s, residencia) = ph
        .pedir(
            Method::POST,
            "/residencias",
            Some(json!({
                "bien_privado_id": bien, "calidad": "tenedor", "autorizado_por": dueno,
                "persona": { "nombre": "Luis Tenedor", "documento": "79123456" },
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{residencia}");
    let inquilino = residencia["persona"]["id"].as_str().expect("persona");
    for (persona, numero) in [(inquilino, "A1B2C3D4"), (dueno.as_str(), "E5F6A7B8")] {
        let (s, v) = tarjeta(&ph, persona, numero).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
    }

    let id = residencia["id"].as_str().expect("id");
    let (s, v) = ph
        .pedir(Method::POST, &format!("/residencias/{id}/terminar"), None)
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{v}");
    assert_eq!(estado_de_la_credencial(&ph, inquilino).await, "revocada");
    assert_eq!(estado_de_la_credencial(&ph, &dueno).await, "activa");

    // Al vender, el dueño que además residía deja de figurar y pierde su tarjeta.
    let (s, v) = ph
        .pedir(
            Method::POST,
            "/residencias",
            Some(json!({
                "bien_privado_id": bien, "calidad": "propietario_residente",
                "persona": { "nombre": "Ana Dueña", "documento": "52123456" },
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (s, v) = ph
        .pedir(
            Method::POST,
            &format!("/bienes-privados/{bien}/transferencias"),
            Some(json!({ "titulares": [{
                "persona": { "nombre": "Nuevo Dueño", "documento": "1010" },
                "porcentaje": "100"
            }]})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(estado_de_la_credencial(&ph, &dueno).await, "revocada");
    let (_, residencias) = ph.pedir(Method::GET, "/residencias", None).await;
    assert_eq!(
        residencias.as_array().map(Vec::len),
        Some(0),
        "{residencias}"
    );
}

// ---------------------------------------------------------------------------------------------
// El código del bien como destino de las planillas
// ---------------------------------------------------------------------------------------------

/// Torre `T1` con los apartamentos `101` y `102` (códigos `T1-101` y `T1-102`).
async fn torre(ph: &Ph) -> (String, String) {
    let (s, torre) = ph
        .pedir(
            Method::POST,
            "/agrupaciones",
            Some(json!({ "tipo": "edificio", "nombre": "Torre 1", "codigo": "T1" })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{torre}");
    let mut ids = Vec::new();
    for numero in ["101", "102"] {
        let b = ph
            .crear_bien(
                json!({ "tipo": "apartamento", "agrupacion_id": torre["id"], "numero": numero }),
            )
            .await;
        ids.push(b["id"].as_str().expect("id").to_owned());
    }
    (ids[0].clone(), ids[1].clone())
}

/// Sube una planilla de `recurso` (`censo`, `mascotas` o `vehiculos`).
async fn subir(ph: &Ph, recurso: &str, planilla: &str) -> Value {
    let ruta = format!("{}/importaciones/{recurso}?nombre=carga.csv", ph.base);
    let (s, v) = ph
        .api
        .subir(&ruta, &ph.admin, planilla.as_bytes().to_vec())
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    v
}

async fn confirmar(ph: &Ph, recurso: &str, vista: &Value) -> (StatusCode, Value) {
    let id = vista["importacion"]["id"].as_str().expect("id");
    ph.pedir(
        Method::POST,
        &format!("/importaciones/{recurso}/{id}/confirmar"),
        None,
    )
    .await
}

fn errores(vista: &Value) -> Vec<(u64, String)> {
    vista["importacion"]["errores"]
        .as_array()
        .expect("errores")
        .iter()
        .map(|e| {
            (
                e["fila"].as_u64().expect("fila"),
                e["columna"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn cambiar_el_numero_no_recalcula_el_codigo(pool: PgPool) {
    let ph = ph(pool).await;
    let (bien, _) = torre(&ph).await;
    let ruta = format!("/bienes-privados/{bien}");
    let (s, v) = ph
        .pedir(Method::PATCH, &ruta, Some(json!({ "numero": "201" })))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["codigo"], "T1-101", "{v}");

    // Solo cambia cuando alguien escribe uno nuevo.
    let (s, v) = ph
        .pedir(Method::PATCH, &ruta, Some(json!({ "codigo": "Apto 201" })))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["codigo"], "Apto 201", "{v}");
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn la_planilla_no_carga_en_un_bien_distinto_del_que_describe(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    let (bien101, _) = torre(&ph).await;
    let (s, v) = ph
        .pedir(
            Method::PATCH,
            &format!("/bienes-privados/{bien101}"),
            Some(json!({ "codigo": "Apto Ana" })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");

    // El código y el número de la fila son de bienes distintos, o el código ya no existe.
    let vista = subir(
        &ph,
        "censo",
        "codigo;agrupacion;numero;nombre;documento;propietario\n\
         T1-102;T1;101;Ana;111;si\n\
         T1-101;;;Eva;333;si\n",
    )
    .await;
    assert_eq!(
        errores(&vista),
        [(2, "numero".to_owned()), (3, "codigo".to_owned())],
        "{vista}"
    );

    // Por agrupación y número se encuentra el bien aunque su código sea propio; el código no
    // distingue mayúsculas.
    let vista = subir(
        &ph,
        "censo",
        "codigo;agrupacion;numero;nombre;documento;propietario\n\
         ;T1;101;Ana;111;si\n\
         t1-102;;;Luis;222;si\n",
    )
    .await;
    assert_eq!(vista["importacion"]["estado"], "validada", "{vista}");
    assert_eq!(vista["filas"][0]["codigo"], "Apto Ana", "{vista}");
    assert_eq!(vista["filas"][1]["codigo"], "T1-102", "{vista}");
}

// ---------------------------------------------------------------------------------------------
// Mascotas y vehículos
// ---------------------------------------------------------------------------------------------

/// Censo de la torre: Ana es dueña y residente del `101`; Luis, dueño del `102`.
async fn censo_de_la_torre(ph: &Ph) {
    let vista = subir(
        ph,
        "censo",
        "codigo;nombre;documento;propietario;residente\n\
         T1-101;Ana;111;si;si\n\
         T1-102;Luis;222;si;no\n",
    )
    .await;
    let (s, v) = confirmar(ph, "censo", &vista).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn las_mascotas_se_cargan_una_sola_vez(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    torre(&ph).await;
    censo_de_la_torre(&ph).await;
    let planilla = "codigo;especie;nombre;potencialmente_peligrosa;vacunas_vencen;documento_responsable\n\
                    T1-101;perro;Toby;si;2027-03-15;111\n\
                    T1-102;gato;Mía;;;\n";

    let vista = subir(&ph, "mascotas", planilla).await;
    assert_eq!(vista["importacion"]["estado"], "validada", "{vista}");
    assert_eq!(vista["importacion"]["resumen"]["mascotas"], 2, "{vista}");
    assert_eq!(cuantos(&pool, "mascotas").await, 0, "solo vista previa");
    let (s, v) = confirmar(&ph, "mascotas", &vista).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(cuantos(&pool, "mascotas").await, 2);

    let otra = subir(&ph, "mascotas", planilla).await;
    assert_eq!(otra["importacion"]["resumen"]["mascotas"], 0, "{otra}");
    assert_eq!(otra["filas"][0]["agrega"], false, "{otra}");
    let (s, v) = confirmar(&ph, "mascotas", &otra).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(cuantos(&pool, "mascotas").await, 2);

    // El responsable es de otro apartamento: no se carga nada.
    let mala = subir(
        &ph,
        "mascotas",
        "codigo;especie;nombre;documento_responsable\nT1-102;perro;Rex;111\n",
    )
    .await;
    assert_eq!(
        errores(&mala),
        [(2, "documento_responsable".to_owned())],
        "{mala}"
    );
    let (s, v) = confirmar(&ph, "mascotas", &mala).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
}

#[sqlx::test(migrator = "MIGRACIONES")]
async fn los_vehiculos_se_cargan_y_una_placa_no_cambia_de_bien(pool: PgPool) {
    let ph = ph(pool.clone()).await;
    torre(&ph).await;
    censo_de_la_torre(&ph).await;
    let planilla = "codigo;tipo;placa;marca;documento_responsable\n\
                    T1-101;carro;abc-123;Mazda;111\n\
                    T1-102;bicicleta;;GW;\n";

    let vista = subir(&ph, "vehiculos", planilla).await;
    assert_eq!(vista["importacion"]["resumen"]["vehiculos"], 2, "{vista}");
    let (s, v) = confirmar(&ph, "vehiculos", &vista).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(cuantos(&pool, "vehiculos").await, 2);

    let otra = subir(&ph, "vehiculos", planilla).await;
    assert_eq!(otra["importacion"]["resumen"]["vehiculos"], 0, "{otra}");

    let mala = subir(&ph, "vehiculos", "codigo;tipo;placa\nT1-102;carro;ABC123\n").await;
    assert_eq!(errores(&mala), [(2, "placa".to_owned())], "{mala}");

    // La confirmación de un tipo no aplica la importación de otro.
    let (s, v) = confirmar(&ph, "mascotas", &otra).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
}

// ---------------------------------------------------------------------------------------------
// Plantillas XLSX
// ---------------------------------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRACIONES")]
async fn las_plantillas_traen_los_codigos_de_la_copropiedad(pool: PgPool) {
    use calamine::{Reader, Xlsx};

    let ph = ph(pool).await;
    torre(&ph).await;
    for (recurso, tercera) in [
        ("censo", "nombre"),
        ("mascotas", "especie"),
        ("vehiculos", "tipo"),
    ] {
        let ruta = format!("{}/importaciones/{recurso}/plantilla", ph.base);
        let (s, tipo, contenido) = ph.api.descargar(&ruta, &ph.admin).await;
        assert_eq!(s, StatusCode::OK, "{recurso}");
        assert!(tipo.ends_with("spreadsheetml.sheet"), "{tipo}");
        let mut libro: Xlsx<_> =
            calamine::open_workbook_from_rs(std::io::Cursor::new(contenido)).expect("xlsx");
        assert_eq!(libro.sheet_names()[0], recurso);
        let encabezados = libro.worksheet_range(recurso).expect("hoja");
        assert_eq!(
            encabezados.get((0, 3)).map(ToString::to_string),
            Some(tercera.to_owned())
        );
        let codigos: Vec<String> = libro
            .worksheet_range("Códigos")
            .expect("hoja de códigos")
            .rows()
            .skip(1)
            .map(|f| f[0].to_string())
            .collect();
        assert_eq!(codigos, ["T1-101", "T1-102"], "{recurso}");

        // La plantilla sin llenar no carga nada.
        let (s, v) = ph
            .api
            .subir(
                &format!("{}/importaciones/{recurso}?nombre={recurso}.xlsx", ph.base),
                &ph.admin,
                ph.api.descargar(&ruta, &ph.admin).await.2,
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        assert_eq!(v["importacion"]["total_filas"], 0, "{v}");
    }

    ph.api.registrar("ajeno").await;
    let ajeno = ph.api.token("ajeno").await;
    let ruta = format!("{}/importaciones/mascotas/plantilla", ph.base);
    let (s, ..) = ph.api.descargar(&ruta, &ajeno).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "sin rol en la copropiedad");
}
