//! Punto de entrada del servicio HTTP de DAD_COPROPIEDAD.

use anyhow::Context;
use infra_archivos::AlmacenLocal;
use shared::{AccesoConfig, AppConfig, ArchivosConfig, LimitesConfig, SeguridadConfig, telemetry};
use tokio::net::TcpListener;

use api::{en_vivo, routes, state::AppState};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = AppConfig::from_env().context("configuración inválida")?;
    let config_archivos =
        ArchivosConfig::from_env().context("configuración de archivos inválida")?;
    telemetry::init(config.log_format);
    tracing::info!(
        ?config,
        ?config_archivos,
        "iniciando dad_copropiedad_api v{}",
        env!("CARGO_PKG_VERSION")
    );

    if config.run_migrations
        && let Some(url) = &config.migrations_database_url
    {
        infra_postgres::migrar(url)
            .await
            .context("falló la ejecución de migraciones")?;
        tracing::info!("migraciones aplicadas");
    }

    let db = infra_postgres::conectar(&config.database_url, config.database_max_connections)
        .await
        .context("no se pudo conectar a PostgreSQL (¿está arriba `docker compose up -d`?)")?;
    infra_postgres::verificar_rol_restringido(&db)
        .await
        .context("APP_DATABASE_URL debe usar el rol restringido `dad_app`")?;

    let archivos =
        AlmacenLocal::desde_config(&config_archivos).context("almacén de archivos inválido")?;

    let seguridad = SeguridadConfig::from_env().context("configuración de seguridad inválida")?;
    if !seguridad.plataforma_exige_segundo_factor {
        tracing::warn!("PLATAFORMA_EXIGE_SEGUNDO_FACTOR=false: solo aceptable en desarrollo");
    }
    let acceso = AccesoConfig::from_env().context("configuración de control de acceso inválida")?;
    let firma_qr = infra_seguridad::FirmaQrEd25519::new(acceso.qr_secreto.as_bytes())
        .context("ACCESO_QR_SECRETO inválido")?;
    let limites = LimitesConfig::from_env().context("configuración de límites inválida")?;
    let mut state = AppState::new(
        db,
        archivos,
        seguridad.plataforma_exige_segundo_factor,
        firma_qr,
    );
    state.registro_abierto = seguridad.registro_abierto;
    state.url_web = shared::config::web_url_publica().context("WEB_URL_PUBLICA inválida")?;
    if state.url_web.is_none() {
        tracing::warn!("WEB_URL_PUBLICA no está definida: los correos salen sin enlaces a la web");
    }
    if seguridad.registro_abierto {
        tracing::warn!("REGISTRO_ABIERTO=true: cualquiera puede crear una cuenta");
    }
    state.limitador = std::sync::Arc::new(api::limite::Limitador::new(api::limite::Limites {
        auth_por_minuto: limites.auth_por_minuto,
        publico_por_minuto: limites.publico_por_minuto,
        confiar_proxy: limites.confiar_proxy,
    }));
    tracing::info!(?limites, "límite de peticiones por IP");
    let facturacion = shared::config::FacturacionConfig::from_env()
        .context("configuración de facturación inválida")?;
    if facturacion.clave_maestra.is_none() {
        tracing::warn!(
            "sin FACTURACION_CLAVE_MAESTRA: la habilitación con el motor propio no está disponible"
        );
    }
    state.cofre = std::sync::Arc::new(infra_seguridad::CofreAesGcm::new(facturacion.clave_maestra));
    state.pie_facturacion = facturacion.pie();
    state.facturacion = infra_facturacion::ProveedorDian::new(
        infra_facturacion::ProveedorSimulado::new(),
        infra_facturacion::MotorPropio::new(
            &facturacion.url_habilitacion,
            &facturacion.url_produccion,
        )
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("cliente del servicio web de la DIAN")?,
    );
    // Tablero en vivo: oyente de `pg_notify` y emisor cada ~500 ms, hasta el apagado.
    let (avisar_apagado, apagado) = tokio::sync::watch::channel(false);
    let esperar = |mut rx: tokio::sync::watch::Receiver<bool>| async move {
        let _ = rx.wait_for(|a| *a).await;
    };
    let oyente = tokio::spawn(en_vivo::escuchar(
        state.db.clone(),
        std::sync::Arc::clone(&state.en_vivo),
        esperar(apagado.clone()),
    ));
    let emisor = tokio::spawn(en_vivo::emitir(
        std::sync::Arc::clone(&state.en_vivo),
        state.unidad.clone(),
        esperar(apagado.clone()),
    ));
    let app = routes::router(state, &config);
    let addr = config.socket_addr()?;
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("no se pudo abrir el puerto {addr}"))?;

    tracing::info!(%addr, "servidor escuchando");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shared::apagado::senal_apagado())
    .await
    .context("error del servidor HTTP")?;
    let _ = avisar_apagado.send(true);
    for t in [oyente, emisor] {
        if let Err(e) = t.await {
            tracing::error!(error = %e, "una tarea del tablero en vivo terminó con error");
        }
    }

    tracing::info!("servidor detenido correctamente");
    Ok(())
}
