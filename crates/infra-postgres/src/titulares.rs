//! Titularidades e importaciones sobre la transacción del tenant.
//!
//! Las reglas del conjunto de titulares vigentes (suma 100 %, un representante, sin solapes) las
//! repite el trigger diferido `trg_titularidades_validar`, que se evalúa al confirmar.

use application::{
    AppError, AppResult, SolicitudPagina,
    puertos::{
        RepositorioImportaciones, RepositorioTitulares,
        copropiedades::{
            ContactoTitular, CreadosPorImportacion, Dependencia, Importacion, RegistrosImportacion,
            ResumenImportacion, Titularidad,
        },
    },
};
use chrono::{DateTime, Utc};
use domain::{
    ArchivoId, BienPrivadoId, CuentaId, DireccionCorreo, EstadoImportacion, ImpedimentoReversion,
    ImportacionId, PersonaId, Porcentaje, Telefono, TipoImportacion, TipoTitularidad,
    TitularidadId, importacion::ErrorFila,
};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::{
    TransaccionPg,
    copropiedades::{error_escritura, opcional},
};

struct FilaTitularidad {
    id: Uuid,
    bien_privado_id: Uuid,
    persona_id: Uuid,
    tipo: String,
    porcentaje: Decimal,
    es_representante: bool,
    vigente_desde: DateTime<Utc>,
    vigente_hasta: Option<DateTime<Utc>>,
    soporte_archivo_id: Option<Uuid>,
}

impl TryFrom<FilaTitularidad> for Titularidad {
    type Error = AppError;

    fn try_from(f: FilaTitularidad) -> AppResult<Self> {
        Ok(Self {
            id: TitularidadId::from_uuid(f.id),
            bien_privado_id: BienPrivadoId::from_uuid(f.bien_privado_id),
            persona_id: PersonaId::from_uuid(f.persona_id),
            tipo: TipoTitularidad::try_from(f.tipo.as_str())?,
            porcentaje: Porcentaje::new(f.porcentaje)?,
            es_representante: f.es_representante,
            vigente_desde: f.vigente_desde,
            vigente_hasta: f.vigente_hasta,
            soporte_archivo_id: f.soporte_archivo_id.map(ArchivoId::from_uuid),
        })
    }
}

impl TransaccionPg {
    async fn titularidades(
        &mut self,
        bien: BienPrivadoId,
        vigentes: bool,
    ) -> AppResult<Vec<Titularidad>> {
        sqlx::query_as!(
            FilaTitularidad,
            "SELECT id, bien_privado_id, persona_id, tipo, porcentaje, es_representante,
                    vigente_desde, vigente_hasta, soporte_archivo_id
             FROM titularidades
             WHERE bien_privado_id = $1 AND (NOT $2 OR vigente_hasta IS NULL)
             ORDER BY vigente_desde DESC, es_representante DESC, id",
            bien.as_uuid(),
            vigentes,
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(AppError::infra)?
        .into_iter()
        .map(Titularidad::try_from)
        .collect()
    }

    /// Serializa los cambios de titulares de un mismo bien privado: dos transferencias
    /// simultáneas no pueden crear dos conjuntos vigentes (la segunda espera y su trigger
    /// diferido ve a la primera).
    async fn bloquear_bien(&mut self, bien: BienPrivadoId) -> AppResult<()> {
        sqlx::query!(
            "SELECT id FROM bienes_privados WHERE id = $1 FOR UPDATE",
            bien.as_uuid()
        )
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(AppError::infra)?;
        Ok(())
    }
}

impl RepositorioTitulares for TransaccionPg {
    async fn contactos_vigentes(&mut self) -> AppResult<Vec<ContactoTitular>> {
        sqlx::query!(
            "SELECT t.bien_privado_id, t.persona_id, p.nombre, p.telefono, p.correo,
                    t.es_representante
             FROM titularidades t
             JOIN personas p ON p.id = t.persona_id
             WHERE t.vigente_hasta IS NULL
             ORDER BY t.bien_privado_id, t.es_representante DESC, normalizar(p.nombre), p.id"
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(AppError::infra)?
        .into_iter()
        .map(|f| {
            Ok(ContactoTitular {
                bien_privado_id: BienPrivadoId::from_uuid(f.bien_privado_id),
                persona_id: PersonaId::from_uuid(f.persona_id),
                nombre: f.nombre,
                telefono: opcional(f.telefono, Telefono::new)?,
                correo: opcional(f.correo, DireccionCorreo::new)?,
                es_representante: f.es_representante,
            })
        })
        .collect()
    }

    async fn titulares_vigentes(&mut self, bien: BienPrivadoId) -> AppResult<Vec<Titularidad>> {
        self.titularidades(bien, true).await
    }

    async fn historial_titulares(&mut self, bien: BienPrivadoId) -> AppResult<Vec<Titularidad>> {
        self.titularidades(bien, false).await
    }

    async fn insertar_titularidad(&mut self, t: &Titularidad) -> AppResult<()> {
        self.bloquear_bien(t.bien_privado_id).await?;
        sqlx::query!(
            "INSERT INTO titularidades (id, tenant_id, bien_privado_id, persona_id, tipo, porcentaje,
                                        es_representante, vigente_desde, vigente_hasta,
                                        soporte_archivo_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            t.id.as_uuid(),
            self.ctx.tenant_id.as_uuid(),
            t.bien_privado_id.as_uuid(),
            t.persona_id.as_uuid(),
            t.tipo.as_str(),
            t.porcentaje.valor(),
            t.es_representante,
            t.vigente_desde,
            t.vigente_hasta,
            t.soporte_archivo_id.map(ArchivoId::as_uuid),
        )
        .execute(&mut *self.tx)
        .await
        .map_err(|e| {
            error_escritura(e, "la persona ya es titular vigente del bien privado", "bien privado o persona")
        })?;
        Ok(())
    }

    async fn terminar_titulares(
        &mut self,
        bien: BienPrivadoId,
        ahora: DateTime<Utc>,
    ) -> AppResult<Vec<TitularidadId>> {
        self.bloquear_bien(bien).await?;
        Ok(sqlx::query_scalar!(
            "UPDATE titularidades SET vigente_hasta = greatest($2, vigente_desde)
             WHERE bien_privado_id = $1 AND vigente_hasta IS NULL
             RETURNING id",
            bien.as_uuid(),
            ahora,
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(AppError::infra)?
        .into_iter()
        .map(TitularidadId::from_uuid)
        .collect())
    }

    async fn designar_representante(
        &mut self,
        bien: BienPrivadoId,
        persona: PersonaId,
    ) -> AppResult<()> {
        self.bloquear_bien(bien).await?;
        // Primero se quita al actual: el índice único de representante no es diferible.
        sqlx::query!(
            "UPDATE titularidades SET es_representante = FALSE
             WHERE bien_privado_id = $1 AND vigente_hasta IS NULL AND es_representante",
            bien.as_uuid(),
        )
        .execute(&mut *self.tx)
        .await
        .map_err(AppError::infra)?;
        sqlx::query!(
            "UPDATE titularidades SET es_representante = TRUE
             WHERE id = (SELECT id FROM titularidades
                         WHERE bien_privado_id = $1 AND persona_id = $2 AND vigente_hasta IS NULL
                         ORDER BY id LIMIT 1)",
            bien.as_uuid(),
            persona.as_uuid(),
        )
        .execute(&mut *self.tx)
        .await
        .map_err(AppError::infra)?;
        Ok(())
    }

    async fn bienes_de_cuenta(&mut self, cuenta: CuentaId) -> AppResult<Vec<BienPrivadoId>> {
        Ok(sqlx::query_scalar!(
            "SELECT DISTINCT t.bien_privado_id
             FROM titularidades t JOIN personas p ON p.id = t.persona_id
             WHERE p.cuenta_id = $1 AND t.vigente_hasta IS NULL
             ORDER BY 1",
            cuenta.as_uuid(),
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(AppError::infra)?
        .into_iter()
        .map(BienPrivadoId::from_uuid)
        .collect())
    }
}

/// Fila de `importaciones`.
struct FilaImportacion {
    id: Uuid,
    tipo: String,
    archivo_id: Uuid,
    estado: String,
    total_filas: i32,
    filas_validas: i32,
    errores: serde_json::Value,
    resumen: serde_json::Value,
    creada_por: Option<Uuid>,
    creada_en: DateTime<Utc>,
    aplicada_en: Option<DateTime<Utc>>,
    revertida_en: Option<DateTime<Utc>>,
    motivo_reversion: Option<String>,
}

impl TryFrom<FilaImportacion> for Importacion {
    type Error = AppError;

    fn try_from(f: FilaImportacion) -> AppResult<Self> {
        Ok(Self {
            id: ImportacionId::from_uuid(f.id),
            tipo: TipoImportacion::try_from(f.tipo.as_str())?,
            archivo_id: ArchivoId::from_uuid(f.archivo_id),
            estado: EstadoImportacion::try_from(f.estado.as_str())?,
            total_filas: u32::try_from(f.total_filas).unwrap_or(0),
            filas_validas: u32::try_from(f.filas_validas).unwrap_or(0),
            errores: serde_json::from_value::<Vec<ErrorFila>>(f.errores)
                .map_err(AppError::infra)?,
            resumen: serde_json::from_value::<ResumenImportacion>(f.resumen)
                .map_err(AppError::infra)?,
            creada_por: f.creada_por.map(CuentaId::from_uuid),
            creada_en: f.creada_en,
            aplicada_en: f.aplicada_en,
            revertida_en: f.revertida_en,
            motivo_reversion: f.motivo_reversion,
        })
    }
}

impl RepositorioImportaciones for TransaccionPg {
    async fn insertar_importacion(&mut self, i: &Importacion) -> AppResult<()> {
        sqlx::query!(
            "INSERT INTO importaciones (id, tenant_id, tipo, archivo_id, estado, total_filas,
                                        filas_validas, errores, resumen, creada_por, creada_en)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
            i.id.as_uuid(),
            self.ctx.tenant_id.as_uuid(),
            i.tipo.as_str(),
            i.archivo_id.as_uuid(),
            i.estado.as_str(),
            i32::try_from(i.total_filas).unwrap_or(i32::MAX),
            i32::try_from(i.filas_validas).unwrap_or(i32::MAX),
            serde_json::to_value(&i.errores).map_err(AppError::infra)?,
            serde_json::to_value(&i.resumen).map_err(AppError::infra)?,
            i.creada_por.map(CuentaId::as_uuid),
            i.creada_en,
        )
        .execute(&mut *self.tx)
        .await
        .map_err(AppError::infra)?;
        Ok(())
    }

    async fn importacion(&mut self, id: ImportacionId) -> AppResult<Option<Importacion>> {
        sqlx::query_as!(
            FilaImportacion,
            "SELECT id, tipo, archivo_id, estado, total_filas, filas_validas, errores, resumen,
                    creada_por, creada_en, aplicada_en, revertida_en, motivo_reversion
             FROM importaciones WHERE id = $1",
            id.as_uuid(),
        )
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(AppError::infra)?
        .map(Importacion::try_from)
        .transpose()
    }

    async fn importaciones(
        &mut self,
        tipo: TipoImportacion,
        pagina: SolicitudPagina,
    ) -> AppResult<Vec<Importacion>> {
        sqlx::query_as!(
            FilaImportacion,
            "SELECT id, tipo, archivo_id, estado, total_filas, filas_validas, errores, resumen,
                    creada_por, creada_en, aplicada_en, revertida_en, motivo_reversion
             FROM importaciones
             WHERE tipo = $1 AND ($2::uuid IS NULL OR id < $2)
             ORDER BY id DESC LIMIT $3",
            tipo.as_str(),
            pagina.despues(),
            pagina.filas_a_consultar(),
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(AppError::infra)?
        .into_iter()
        .map(Importacion::try_from)
        .collect()
    }

    async fn registrar_creados(
        &mut self,
        id: ImportacionId,
        creados: &CreadosPorImportacion,
    ) -> AppResult<()> {
        let bienes: Vec<Uuid> = creados.bienes.iter().map(|b| b.as_uuid()).collect();
        let (clases, ids): (Vec<String>, Vec<Uuid>) = creados
            .agrupaciones
            .iter()
            .map(|g| ("agrupacion", g.as_uuid()))
            .chain(bienes.iter().map(|b| ("bien_privado", *b)))
            .chain(creados.personas.iter().map(|p| ("persona", p.as_uuid())))
            .chain(creados.cuadro.iter().map(|c| ("cuadro", c.as_uuid())))
            .map(|(clase, id)| (clase.to_owned(), id))
            .unzip();
        sqlx::query!(
            "INSERT INTO importacion_registros (tenant_id, importacion_id, clase, registro_id)
             SELECT $1::uuid, $2::uuid, c.clase, c.id FROM unnest($3::text[], $4::uuid[]) AS c (clase, id)
             UNION ALL
             SELECT $1::uuid, $2::uuid, 'titularidad', t.id FROM titularidades t
             WHERE t.bien_privado_id = ANY ($5)",
            self.ctx.tenant_id.as_uuid(),
            id.as_uuid(),
            &clases,
            &ids,
            &bienes,
        )
        .execute(&mut *self.tx)
        .await
        .map_err(AppError::infra)?;
        Ok(())
    }

    async fn registros_de_importacion(
        &mut self,
        id: ImportacionId,
    ) -> AppResult<RegistrosImportacion> {
        let f = sqlx::query!(
            r#"SELECT
                 count(*) FILTER (WHERE g.clase = 'bien_privado') AS "bienes!",
                 count(*) FILTER (WHERE g.clase = 'persona') AS "personas!",
                 count(*) FILTER (WHERE g.clase = 'titularidad') AS "titulares!",
                 count(*) FILTER (WHERE g.clase = 'agrupacion') AS "agrupaciones!",
                 count(*) FILTER (WHERE g.clase = 'cuadro') AS "cuadros!",
                 count(*) FILTER (WHERE coalesce(p.actualizado_en, b.actualizado_en)
                                        > i.aplicada_en) AS "editados!"
               FROM importacion_registros g
               JOIN importaciones i ON i.id = g.importacion_id
               LEFT JOIN personas p ON g.clase = 'persona' AND p.id = g.registro_id
               LEFT JOIN bienes_privados b ON g.clase = 'bien_privado' AND b.id = g.registro_id
               WHERE g.importacion_id = $1"#,
            id.as_uuid(),
        )
        .fetch_one(&mut *self.tx)
        .await
        .map_err(AppError::infra)?;
        let n = |v: i64| u32::try_from(v).unwrap_or(u32::MAX);
        Ok(RegistrosImportacion {
            bienes_privados: n(f.bienes),
            personas: n(f.personas),
            titulares: n(f.titulares),
            agrupaciones: n(f.agrupaciones),
            cuadros: n(f.cuadros),
            editados: n(f.editados),
        })
    }

    async fn dependencias_de_importacion(
        &mut self,
        id: ImportacionId,
    ) -> AppResult<Vec<Dependencia>> {
        let filas = sqlx::query!(
            r#"SELECT concepto AS "concepto!", sum(cantidad)::bigint AS "cantidad!"
               FROM importacion_dependencias($1) GROUP BY concepto ORDER BY concepto"#,
            id.as_uuid(),
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(AppError::infra)?;
        Ok(filas
            .into_iter()
            .map(|f| Dependencia {
                concepto: f.concepto,
                cantidad: u32::try_from(f.cantidad).unwrap_or(u32::MAX),
            })
            .collect())
    }

    async fn revertir_importacion(
        &mut self,
        id: ImportacionId,
        cuenta: Option<CuentaId>,
        motivo: &str,
        ahora: DateTime<Utc>,
    ) -> AppResult<Option<ImpedimentoReversion>> {
        let resultado = sqlx::query_scalar!(
            r#"SELECT revertir_importacion($1, $2, $3, $4) AS "resultado!""#,
            id.as_uuid(),
            cuenta.map(CuentaId::as_uuid) as Option<Uuid>,
            motivo,
            ahora,
        )
        .fetch_one(&mut *self.tx)
        .await
        .map_err(|e| error_escritura(e, "la importación ya se revirtió", "algo usa lo que creó"))?;
        match resultado.as_str() {
            "revertida" => Ok(None),
            otro => Ok(Some(ImpedimentoReversion::try_from(otro)?)),
        }
    }

    async fn marcar_aplicada(
        &mut self,
        id: ImportacionId,
        resumen: &ResumenImportacion,
        ahora: DateTime<Utc>,
    ) -> AppResult<()> {
        sqlx::query!(
            "UPDATE importaciones SET estado = 'aplicada', resumen = $2, aplicada_en = $3
             WHERE id = $1",
            id.as_uuid(),
            serde_json::to_value(resumen).map_err(AppError::infra)?,
            ahora,
        )
        .execute(&mut *self.tx)
        .await
        .map_err(AppError::infra)?;
        Ok(())
    }
}
