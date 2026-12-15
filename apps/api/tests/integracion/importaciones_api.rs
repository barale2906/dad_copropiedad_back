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
