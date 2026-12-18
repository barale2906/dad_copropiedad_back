//! Habilitación de módulos por entidad (venta por módulo, uno a uno; ADR 0016).
//!
//! Los casos de uso de cada módulo llaman a [`exigir_modulo`] (o a `exigir_modulo_en` dentro de
//! su transacción) antes de operar; las rutas de copropiedad pasan antes por
//! [`exigir_copropiedad`]. Habilitar y terminar módulos es una operación de la plataforma: exige
//! `plataforma.modulos.gestionar`, los módulos de la PH ([`Modulo::exige_copropiedad`]) solo se
//! habilitan en una copropiedad y actúa en la entidad sin permisos de copropiedad.

use chrono::{DateTime, Utc};
use domain::{ConjuntoPermisos, Modulo, Permiso, TenantId, TipoEntidad};

use crate::{
    AppError, AppResult, Contexto, ContextoPlataforma,
    auditoria::{AccionAuditoria, DetalleAuditoria, EventoAuditoria},
    puertos::{
        RegistroAuditoria, Reloj, RepositorioCopropiedad, RepositorioModulos, Transaccion,
        UnidadDeTrabajo, modulos::PeriodoModulo,
    },
};

pub(crate) const ACCION_HABILITAR: AccionAuditoria =
    AccionAuditoria::new("plataforma.modulo.habilitar");
pub(crate) const ACCION_TERMINAR: AccionAuditoria =
    AccionAuditoria::new("plataforma.modulo.terminar");

/// Como [`exigir_modulo`], pero dentro de una transacción ya abierta (los casos de uso de un
/// módulo vendible lo verifican en su propia transacción).
///
/// # Errors
///
/// [`AppError::ModuloNoHabilitado`] si el módulo no está habilitado.
pub(crate) async fn exigir_modulo_en<T: RepositorioModulos>(
    tx: &mut T,
    reloj: &impl Reloj,
    modulo: Modulo,
) -> AppResult<()> {
    if tx.modulo_habilitado(modulo, reloj.ahora()).await? {
        Ok(())
    } else {
        Err(AppError::ModuloNoHabilitado(modulo))
    }
}

/// Exige que la entidad de la transacción tenga habilitado **alguno** de los módulos (lo que
/// comparten varios, como el perfil tributario de la contabilidad y la facturación).
///
/// # Errors
///
/// [`AppError::ModuloNoHabilitado`] con el primero de la lista si no tiene ninguno.
pub(crate) async fn exigir_algun_modulo_en<T: RepositorioModulos>(
    tx: &mut T,
    reloj: &impl Reloj,
    modulos: &[Modulo],
) -> AppResult<()> {
    for m in modulos {
        if tx.modulo_habilitado(*m, reloj.ahora()).await? {
            return Ok(());
        }
    }
    Err(AppError::ModuloNoHabilitado(*modulos.first().ok_or_else(
        || AppError::Validacion("sin módulos que exigir".into()),
    )?))
}

/// Abre la transacción de la entidad exigiendo los permisos (alguno de `permisos`) y alguno de
/// los `modulos`: lo que comparten varios módulos vendibles (las ventas y lo tributario de la
/// contabilidad y la facturación).
///
/// # Errors
///
/// [`AppError::SinPermiso`] o [`AppError::ModuloNoHabilitado`].
pub(crate) async fn abrir_con_modulos<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    permisos: &[Permiso],
    modulos: &[Modulo],
) -> AppResult<U::Transaccion>
where
    U: UnidadDeTrabajo,
    U::Transaccion: RepositorioModulos,
{
    ctx.exigir_alguno(permisos)?;
    let mut tx = unidad.iniciar(ctx).await?;
    exigir_algun_modulo_en(&mut tx, reloj, modulos).await?;
    Ok(tx)
}

/// Exige que la copropiedad del contexto tenga el módulo habilitado ahora.
///
/// # Errors
///
/// [`AppError::ModuloNoHabilitado`] si no lo tiene.
pub async fn exigir_modulo<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
    modulo: Modulo,
) -> AppResult<()>
where
    U: UnidadDeTrabajo,
    U::Transaccion: RepositorioModulos,
{
    let mut tx = unidad.iniciar(ctx).await?;
    if tx.modulo_habilitado(modulo, reloj.ahora()).await? {
        Ok(())
    } else {
        Err(AppError::ModuloNoHabilitado(modulo))
    }
}

/// Exige que la entidad del contexto sea una copropiedad (tenga su fila en `copropiedades`): es
/// la puerta de toda ruta `/copropiedades/{copropiedad_id}/…`.
///
/// # Errors
///
/// [`AppError::NoEncontrado`] si la entidad no es una copropiedad.
pub async fn exigir_copropiedad<U>(unidad: &U, ctx: &Contexto) -> AppResult<()>
where
    U: UnidadDeTrabajo,
    U::Transaccion: RepositorioCopropiedad,
{
    if unidad.iniciar(ctx).await?.ficha().await?.is_some() {
        Ok(())
    } else {
        Err(AppError::NoEncontrado("copropiedad"))
    }
}

/// Contexto con el que la plataforma actúa en la copropiedad: su operador como actor (para la
/// auditoría) y ningún permiso de copropiedad.
fn en_copropiedad(ctx: &ContextoPlataforma, tenant: TenantId) -> Contexto {
    Contexto {
        tenant_id: tenant,
        actor_id: ctx.actor_id,
        request_id: ctx.request_id.clone(),
        permisos: ConjuntoPermisos::vacio(),
    }
}

/// Habilita el módulo en la copropiedad desde `desde` (por defecto, ahora) hasta `hasta` (por
/// defecto, sin fin).
///
/// # Errors
///
/// [`AppError::SinPermiso`] sin `plataforma.modulos.gestionar`; [`AppError::Validacion`] si
/// `hasta` no es posterior a `desde`; [`AppError::NoEncontrado`] si se pide un módulo de la PH
/// ([`Modulo::exige_copropiedad`]) para una entidad que no es copropiedad (o no existe).
pub async fn habilitar_modulo<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &ContextoPlataforma,
    tenant: TenantId,
    modulo: Modulo,
    desde: Option<DateTime<Utc>>,
    hasta: Option<DateTime<Utc>>,
) -> AppResult<PeriodoModulo>
where
    U: UnidadDeTrabajo,
    U::Transaccion: RepositorioModulos + RepositorioCopropiedad + RegistroAuditoria,
{
    let periodo = PeriodoModulo {
        modulo,
        desde: desde.unwrap_or_else(|| reloj.ahora()),
        hasta,
    };
    ctx.exigir(Permiso::PlataformaModulosGestionar)?;
    if periodo.hasta.is_some_and(|h| h <= periodo.desde) {
        return Err(AppError::Validacion(
            "la fecha de fin debe ser posterior a la de inicio".into(),
        ));
    }
    let ctx = &en_copropiedad(ctx, tenant);
    let mut tx = unidad.iniciar(ctx).await?;
    // Los módulos de la PH solo existen en una copropiedad (la entidad sin fila en
    // `copropiedades`, o que no existe, no lo es).
    if modulo.exige_copropiedad() && tx.ficha().await?.is_none() {
        return Err(AppError::NoEncontrado("copropiedad"));
    }
    tx.insertar_periodo(&periodo).await?;
    let detalle = DetalleAuditoria::vacio()
        .con("modulo", modulo.as_str())?
        .con("desde", periodo.desde.to_rfc3339())?
        .con("hasta", periodo.hasta.map(|h| h.to_rfc3339()))?;
    tx.registrar(evento(ACCION_HABILITAR, ctx).con_detalle(detalle))
        .await?;
    tx.confirmar().await?;
    Ok(periodo)
}

/// Termina el módulo en la copropiedad desde ahora (los periodos abiertos se cierran; el
/// historial se conserva). Devuelve cuántos periodos cerró.
///
/// Las asambleas no se pueden dejar sin módulo a medias: con una reunión programada o en curso
/// el módulo no termina (hay que cerrarla o cancelarla antes).
///
/// # Errors
///
/// - [`AppError::SinPermiso`] sin `plataforma.modulos.gestionar`.
/// - [`AppError::Conflicto`] al terminar [`Modulo::Asambleas`] con una reunión convocada, en
///   registro, instalada o suspendida.
pub async fn terminar_modulo<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &ContextoPlataforma,
    tenant: TenantId,
    modulo: Modulo,
) -> AppResult<u64>
where
    U: UnidadDeTrabajo,
    U::Transaccion: RepositorioModulos + RegistroAuditoria,
{
    ctx.exigir(Permiso::PlataformaModulosGestionar)?;
    let ctx = &en_copropiedad(ctx, tenant);
    let mut tx = unidad.iniciar(ctx).await?;
    if modulo == Modulo::Asambleas && tx.reuniones_sin_cerrar().await? > 0 {
        return Err(AppError::Conflicto(
            "hay asambleas programadas o en curso: ciérrelas o cancélelas antes de terminar el módulo"
                .into(),
        ));
    }
    let terminados = tx.terminar_periodos(modulo, reloj.ahora()).await?;
    if terminados > 0 {
        let detalle = DetalleAuditoria::vacio().con("modulo", modulo.as_str())?;
        tx.registrar(evento(ACCION_TERMINAR, ctx).con_detalle(detalle))
            .await?;
    }
    tx.confirmar().await?;
    Ok(terminados)
}

/// Lo que la cuenta puede hacer en la entidad: con esto el frontend muestra u oculta opciones.
/// El backend vuelve a exigir permisos y módulos en cada operación.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capacidades {
    /// Propiedad horizontal, empresa o la plataforma: decide qué menús existen.
    pub tipo: TipoEntidad,
    /// Permisos efectivos de la cuenta (unión de sus roles vigentes).
    pub permisos: ConjuntoPermisos,
    /// Módulos habilitados ahora, en el orden de [`Modulo::TODOS`].
    pub modulos: Vec<Modulo>,
    /// Zona horaria IANA de la entidad: toda cuenta con un rol la recibe para mostrar las
    /// fechas en la hora de la entidad, no en la del navegador.
    pub zona_horaria: String,
}

/// Tipo de la entidad, permisos de la cuenta del contexto y módulos habilitados.
///
/// No exige un permiso: no lee datos de negocio, solo devuelve los permisos que el contexto ya
/// trae (los de quien pregunta) y qué módulos tiene contratados su copropiedad.
///
/// # Errors
///
/// [`AppError::Infraestructura`] si falla la base de datos.
pub async fn capacidades<U>(
    unidad: &U,
    reloj: &impl Reloj,
    ctx: &Contexto,
) -> AppResult<Capacidades>
where
    U: UnidadDeTrabajo,
    U::Transaccion: RepositorioModulos,
{
    let mut tx = unidad.iniciar(ctx).await?;
    let habilitados = tx.modulos_habilitados(reloj.ahora()).await?;
    let tipo = tx.tipo_entidad().await?;
    let zona_horaria = tx.zona_horaria_entidad().await?;
    Ok(Capacidades {
        tipo,
        zona_horaria,
        permisos: ctx.permisos.clone(),
        modulos: Modulo::TODOS
            .iter()
            .copied()
            .filter(|m| habilitados.contains(m))
            .collect(),
    })
}

fn evento(accion: AccionAuditoria, ctx: &Contexto) -> EventoAuditoria {
    EventoAuditoria::ok(accion, "copropiedad", ctx.tenant_id.as_uuid())
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::puertos::unidad_trabajo::memoria::UnidadEnMemoria;

    fn plataforma() -> ContextoPlataforma {
        ContextoPlataforma::sistema()
    }

    struct RelojEn(DateTime<Utc>);

    impl Reloj for RelojEn {
        fn ahora(&self) -> DateTime<Utc> {
            self.0
        }
    }

    fn dia(d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, d, 12, 0, 0)
            .single()
            .expect("fecha válida")
    }

    #[tokio::test]
    async fn sin_contrato_el_modulo_no_esta_habilitado() {
        let unidad = UnidadEnMemoria::default();

        let err = exigir_modulo(
            &unidad,
            &RelojEn(dia(6)),
            &Contexto::new(TenantId::nuevo()),
            Modulo::Asambleas,
        )
        .await
        .expect_err("no habilitado");

        assert!(matches!(
            err,
            AppError::ModuloNoHabilitado(Modulo::Asambleas)
        ));
    }

    #[tokio::test]
    async fn habilitado_solo_dentro_del_periodo_y_solo_ese_modulo() {
        let unidad = UnidadEnMemoria::default();
        let ctx = Contexto::new(TenantId::nuevo());
        habilitar_modulo(
            &unidad,
            &RelojEn(dia(1)),
            &plataforma(),
            ctx.tenant_id,
            Modulo::Asambleas,
            Some(dia(5)),
            Some(dia(10)),
        )
        .await
        .expect("habilita");

        for (d, esperado) in [(4, false), (5, true), (9, true), (10, false)] {
            let res = exigir_modulo(&unidad, &RelojEn(dia(d)), &ctx, Modulo::Asambleas).await;
            assert_eq!(res.is_ok(), esperado, "día {d}");
        }
        assert!(
            exigir_modulo(&unidad, &RelojEn(dia(6)), &ctx, Modulo::ControlAcceso)
                .await
                .is_err()
        );
        assert_eq!(unidad.confirmados()[0].1.accion, ACCION_HABILITAR);
    }

    #[tokio::test]
    async fn terminar_asambleas_con_una_reunion_programada_o_en_curso_es_conflicto() {
        let unidad = UnidadEnMemoria::default();
        let tenant = TenantId::nuevo();
        habilitar_modulo(
            &unidad,
            &RelojEn(dia(1)),
            &plataforma(),
            tenant,
            Modulo::Asambleas,
            None,
            None,
        )
        .await
        .expect("habilita");
        unidad.fijar_reuniones_sin_cerrar(1);

        let r = terminar_modulo(
            &unidad,
            &RelojEn(dia(8)),
            &plataforma(),
            tenant,
            Modulo::Asambleas,
        )
        .await;

        assert!(matches!(r, Err(AppError::Conflicto(_))));
        let ctx = Contexto::new(tenant);
        assert!(
            exigir_modulo(&unidad, &RelojEn(dia(9)), &ctx, Modulo::Asambleas)
                .await
                .is_ok(),
            "el módulo sigue habilitado"
        );

        unidad.fijar_reuniones_sin_cerrar(0);
        let terminados = terminar_modulo(
            &unidad,
            &RelojEn(dia(10)),
            &plataforma(),
            tenant,
            Modulo::Asambleas,
        )
        .await
        .expect("sin reuniones pendientes termina");
        assert_eq!(terminados, 1);
    }

    #[tokio::test]
    async fn otro_modulo_termina_aunque_haya_reuniones_sin_cerrar() {
        let unidad = UnidadEnMemoria::default();
        let tenant = TenantId::nuevo();
        habilitar_modulo(
            &unidad,
            &RelojEn(dia(1)),
            &plataforma(),
            tenant,
            Modulo::GestionAdministrativa,
            None,
            None,
        )
        .await
        .expect("habilita");
        unidad.fijar_reuniones_sin_cerrar(3);

        let terminados = terminar_modulo(
            &unidad,
            &RelojEn(dia(8)),
            &plataforma(),
            tenant,
            Modulo::GestionAdministrativa,
        )
        .await
        .expect("termina");

        assert_eq!(terminados, 1);
    }

    #[tokio::test]
    async fn terminar_cierra_el_periodo_abierto_y_queda_auditado() {
        let unidad = UnidadEnMemoria::default();
        let ctx = Contexto::new(TenantId::nuevo());
        habilitar_modulo(
            &unidad,
            &RelojEn(dia(1)),
            &plataforma(),
            ctx.tenant_id,
            Modulo::GestionAdministrativa,
            None,
            None,
        )
        .await
        .expect("habilita");

        let terminados = terminar_modulo(
            &unidad,
            &RelojEn(dia(8)),
            &plataforma(),
            ctx.tenant_id,
            Modulo::GestionAdministrativa,
        )
        .await
        .expect("termina");

        assert_eq!(terminados, 1);
        assert!(
            exigir_modulo(
                &unidad,
                &RelojEn(dia(7)),
                &ctx,
                Modulo::GestionAdministrativa
            )
            .await
            .is_ok()
        );
        assert!(
            exigir_modulo(
                &unidad,
                &RelojEn(dia(8)),
                &ctx,
                Modulo::GestionAdministrativa
            )
            .await
            .is_err()
        );
        assert_eq!(unidad.confirmados()[1].1.accion, ACCION_TERMINAR);
    }

    #[tokio::test]
    async fn periodo_invertido_se_rechaza() {
        let unidad = UnidadEnMemoria::default();

        let err = habilitar_modulo(
            &unidad,
            &RelojEn(dia(1)),
            &plataforma(),
            TenantId::nuevo(),
            Modulo::Asambleas,
            Some(dia(5)),
            Some(dia(5)),
        )
        .await
        .expect_err("inválido");

        assert!(matches!(err, AppError::Validacion(_)));
    }

    #[tokio::test]
    async fn capacidades_son_los_permisos_de_la_cuenta_y_los_modulos_vigentes() {
        let unidad = UnidadEnMemoria::default();
        let tenant = TenantId::nuevo();
        for (modulo, desde, hasta) in [
            (Modulo::GestionAdministrativa, dia(1), None),
            (Modulo::Asambleas, dia(1), None),
            (Modulo::ControlAcceso, dia(1), Some(dia(3))),
        ] {
            habilitar_modulo(
                &unidad,
                &RelojEn(dia(1)),
                &plataforma(),
                tenant,
                modulo,
                Some(desde),
                hasta,
            )
            .await
            .expect("habilita");
        }
        let permisos: ConjuntoPermisos = [domain::Permiso::AsambleasVer].into_iter().collect();
        let cuenta = Contexto::de_cuenta(tenant, domain::CuentaId::nuevo(), permisos.clone());

        let c = capacidades(&unidad, &RelojEn(dia(6)), &cuenta)
            .await
            .expect("capacidades");

        assert_eq!(c.permisos, permisos);
        // El vencido no aparece; el orden es el de `Modulo::TODOS`, no el de alta.
        assert_eq!(
            c.modulos,
            vec![Modulo::Asambleas, Modulo::GestionAdministrativa]
        );
    }

    #[tokio::test]
    async fn sin_modulos_contratados_las_capacidades_no_traen_modulos() {
        let unidad = UnidadEnMemoria::default();

        let c = capacidades(&unidad, &RelojEn(dia(6)), &Contexto::new(TenantId::nuevo()))
            .await
            .expect("capacidades");

        assert!(c.modulos.is_empty());
        assert_eq!(c.tipo, TipoEntidad::Empresa, "sin vertical es una empresa");
    }

    #[tokio::test]
    async fn sin_el_permiso_de_plataforma_no_se_habilita_ni_termina_un_modulo() {
        let unidad = UnidadEnMemoria::default();
        let tenant = TenantId::nuevo();
        let soporte = ContextoPlataforma::de_cuenta(
            domain::CuentaId::nuevo(),
            [Permiso::PlataformaCuentasBloquear].into_iter().collect(),
            None,
        );
        let sin_permiso = |r: AppResult<_>| {
            matches!(
                r,
                Err(AppError::SinPermiso(Permiso::PlataformaModulosGestionar))
            )
        };

        let habilitado = habilitar_modulo(
            &unidad,
            &RelojEn(dia(1)),
            &soporte,
            tenant,
            Modulo::Asambleas,
            None,
            None,
        )
        .await;
        let terminado = terminar_modulo(
            &unidad,
            &RelojEn(dia(1)),
            &soporte,
            tenant,
            Modulo::Asambleas,
        )
        .await;

        assert!(sin_permiso(habilitado.map(|_| ())));
        assert!(sin_permiso(terminado.map(|_| ())));
        assert!(unidad.confirmados().is_empty(), "nada se confirmó");
    }
}
