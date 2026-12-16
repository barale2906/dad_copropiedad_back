//! Puerto del censo (plan 07a): residencias, vehículos, mascotas, propuestas de cambio y los
//! libros de propietarios y residentes. Se usa dentro de la transacción de una copropiedad.

use std::future::Future;

use chrono::{DateTime, NaiveDate, Utc};
use domain::{
    ArchivoId, BienPrivadoId, CalidadResidencia, CambioCensoId, CodigoBienPrivado, CuentaId,
    Documento, EspecieMascota, EstadoCambioCenso, EstadoMascota, MascotaId, PersonaId, Placa,
    Porcentaje, ResidenciaId, TipoCambioCenso, TipoDocumento, TipoTitularidad, TipoVehiculo,
    VehiculoId,
};
use rust_decimal::Decimal;

use crate::AppResult;

/// Residencia de una persona en un bien privado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Residencia {
    pub id: ResidenciaId,
    pub bien_privado_id: BienPrivadoId,
    pub persona_id: PersonaId,
    pub calidad: CalidadResidencia,
    /// Cabeza del bien privado ante la copropiedad.
    pub es_responsable: bool,
    /// Propietario que autoriza al tenedor.
    pub autorizado_por: Option<PersonaId>,
    pub contrato_archivo_id: Option<ArchivoId>,
    pub vigente_desde: DateTime<Utc>,
    pub vigente_hasta: Option<DateTime<Utc>>,
    /// El propietario autorizó sus reservas (tenedores, cuando la política lo exige).
    pub reservas_autorizadas: bool,
}

/// Vehículo de un bien privado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vehiculo {
    pub id: VehiculoId,
    pub bien_privado_id: BienPrivadoId,
    pub persona_id: Option<PersonaId>,
    pub tipo: TipoVehiculo,
    pub placa: Option<Placa>,
    pub marca: Option<String>,
    pub color: Option<String>,
    pub tarjeta_archivo_id: Option<ArchivoId>,
    pub vigente_desde: DateTime<Utc>,
    pub vigente_hasta: Option<DateTime<Utc>>,
}

/// Mascota de un bien privado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mascota {
    pub id: MascotaId,
    pub bien_privado_id: BienPrivadoId,
    pub responsable_id: Option<PersonaId>,
    pub especie: EspecieMascota,
    pub nombre: String,
    pub raza: Option<String>,
    pub potencialmente_peligrosa: bool,
    pub poliza_numero: Option<String>,
    pub poliza_vence: Option<NaiveDate>,
    pub poliza_archivo_id: Option<ArchivoId>,
    pub vacunas_vencen: Option<NaiveDate>,
    pub carne_archivo_id: Option<ArchivoId>,
    pub esterilizada: bool,
    pub foto_archivo_id: Option<ArchivoId>,
    pub estado: EstadoMascota,
}

/// Propuesta de cambio del censo. `datos` es la solicitud serializada (JSON) del registro que
/// se crearía al aprobarla.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CambioCenso {
    pub id: CambioCensoId,
    pub bien_privado_id: BienPrivadoId,
    pub tipo: TipoCambioCenso,
    pub datos: serde_json::Value,
    pub estado: EstadoCambioCenso,
    pub propuesto_por: CuentaId,
    pub propuesto_en: DateTime<Utc>,
    pub revisado_por: Option<CuentaId>,
    pub revisado_en: Option<DateTime<Utc>>,
    pub motivo: Option<String>,
    pub resultado_id: Option<uuid::Uuid>,
}

/// Fila del libro de propietarios a una fecha de corte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaLibroPropietarios {
    pub codigo: CodigoBienPrivado,
    pub coeficiente: Option<Decimal>,
    pub nombre: String,
    pub tipo_documento: Option<TipoDocumento>,
    pub documento: Option<Documento>,
    pub tipo: TipoTitularidad,
    pub porcentaje: Porcentaje,
    pub es_representante: bool,
    pub vigente_desde: DateTime<Utc>,
}

/// Fila del libro de residentes a una fecha de corte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaLibroResidentes {
    pub codigo: CodigoBienPrivado,
    pub nombre: String,
    pub tipo_documento: Option<TipoDocumento>,
    pub documento: Option<Documento>,
    pub calidad: CalidadResidencia,
    pub es_responsable: bool,
    pub vigente_desde: DateTime<Utc>,
}

/// Persistencia del censo: residencias, vehículos, mascotas, propuestas de cambio y libros.
pub trait RepositorioCenso: Send {
    /// Residencias (de un bien o de todos), vigentes o con su historial, más recientes primero.
    fn residencias(
        &mut self,
        bien: Option<BienPrivadoId>,
        incluir_terminadas: bool,
    ) -> impl Future<Output = AppResult<Vec<Residencia>>> + Send;

    /// Residencia por su id.
    fn residencia(
        &mut self,
        id: ResidenciaId,
    ) -> impl Future<Output = AppResult<Option<Residencia>>> + Send;

    /// Residencias vigentes de la persona vinculada a la cuenta («mis residencias»).
    fn residencias_de_cuenta(
        &mut self,
        cuenta: CuentaId,
    ) -> impl Future<Output = AppResult<Vec<Residencia>>> + Send;

    /// # Errors
    ///
    /// [`crate::AppError::Conflicto`] si la persona ya reside allí o ya hay otro responsable.
    fn insertar_residencia(&mut self, r: &Residencia)
    -> impl Future<Output = AppResult<()>> + Send;

    /// Termina la residencia (el rol `residente` derivado vence en la misma transacción).
    fn terminar_residencia(
        &mut self,
        id: ResidenciaId,
        ahora: DateTime<Utc>,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// Deja una residencia vigente como la persona principal (responsable) de su bien.
    ///
    /// # Errors
    ///
    /// [`crate::AppError::Conflicto`] si el bien ya tiene otro responsable vigente.
    fn designar_responsable(
        &mut self,
        id: ResidenciaId,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// Vehículos por bien o por placa (los retirados, solo si se piden).
    fn vehiculos(
        &mut self,
        bien: Option<BienPrivadoId>,
        placa: Option<&Placa>,
        incluir_retirados: bool,
    ) -> impl Future<Output = AppResult<Vec<Vehiculo>>> + Send;

    /// Vehículo por su id.
    fn vehiculo(
        &mut self,
        id: VehiculoId,
    ) -> impl Future<Output = AppResult<Option<Vehiculo>>> + Send;

    /// # Errors
    ///
    /// [`crate::AppError::Conflicto`] si la placa ya está vigente en la copropiedad.
    fn insertar_vehiculo(&mut self, v: &Vehiculo) -> impl Future<Output = AppResult<()>> + Send;

    /// Retira el vehículo del censo (libera su placa).
    fn retirar_vehiculo(
        &mut self,
        id: VehiculoId,
        ahora: DateTime<Utc>,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// Mascotas del bien o de toda la copropiedad (solo las activas si se pide).
    fn mascotas(
        &mut self,
        bien: Option<BienPrivadoId>,
        solo_activas: bool,
    ) -> impl Future<Output = AppResult<Vec<Mascota>>> + Send;

    /// Mascota por su id.
    fn mascota(&mut self, id: MascotaId)
    -> impl Future<Output = AppResult<Option<Mascota>>> + Send;

    /// Guarda una mascota nueva.
    fn insertar_mascota(&mut self, m: &Mascota) -> impl Future<Output = AppResult<()>> + Send;

    /// Guarda los cambios de una mascota.
    fn actualizar_mascota(&mut self, m: &Mascota) -> impl Future<Output = AppResult<()>> + Send;

    /// Propuestas de cambio del censo por estado y por quien las propuso.
    fn cambios(
        &mut self,
        estado: Option<EstadoCambioCenso>,
        propuesto_por: Option<CuentaId>,
    ) -> impl Future<Output = AppResult<Vec<CambioCenso>>> + Send;

    /// Propuesta de cambio por su id.
    fn cambio(
        &mut self,
        id: CambioCensoId,
    ) -> impl Future<Output = AppResult<Option<CambioCenso>>> + Send;

    /// Guarda una propuesta de cambio (no toca el censo hasta aprobarla).
    fn insertar_cambio(&mut self, c: &CambioCenso) -> impl Future<Output = AppResult<()>> + Send;

    /// Guarda la resolución (estado, revisor, motivo, resultado).
    fn resolver_cambio(&mut self, c: &CambioCenso) -> impl Future<Output = AppResult<()>> + Send;

    /// ¿La cuenta es titular vigente o residente vigente del bien privado?
    fn cuenta_vinculada_a_bien(
        &mut self,
        cuenta: CuentaId,
        bien: BienPrivadoId,
    ) -> impl Future<Output = AppResult<bool>> + Send;

    /// Libro de propietarios con los titulares vigentes al corte.
    fn libro_propietarios(
        &mut self,
        corte: DateTime<Utc>,
    ) -> impl Future<Output = AppResult<Vec<FilaLibroPropietarios>>> + Send;

    /// Libro de residentes con las residencias vigentes al corte.
    fn libro_residentes(
        &mut self,
        corte: DateTime<Utc>,
    ) -> impl Future<Output = AppResult<Vec<FilaLibroResidentes>>> + Send;

    /// Residentes vigentes sin autorización de tratamiento para `administracion`.
    fn residentes_sin_autorizacion(
        &mut self,
    ) -> impl Future<Output = AppResult<Vec<PersonaId>>> + Send;
}

// ---------------------------------------------------------------------------------------------
// Campañas de actualización (plan 10, fase 5)
// ---------------------------------------------------------------------------------------------

/// Campaña de actualización del censo enviada por WhatsApp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampanaCenso {
    pub id: domain::CampanaCensoId,
    pub creada_por: Option<CuentaId>,
    pub creada_en: DateTime<Utc>,
    /// Plantillas encoladas.
    pub enviados: u32,
}

/// Campaña con sus contadores de respuesta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumenCampanaCenso {
    pub campana: CampanaCenso,
    pub confirmados: u32,
    pub con_cambios: u32,
    /// Respuestas con cambios que la administración aún no atiende.
    pub por_atender: u32,
}

/// Responsable de un bien a quien se envía la campaña.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestinatarioCampanaCenso {
    pub persona: PersonaId,
    pub bien: BienPrivadoId,
    pub codigo: String,
    pub telefono: String,
}

/// Respuesta de una persona por un bien.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RespuestaCenso {
    pub campana: domain::CampanaCensoId,
    pub persona: PersonaId,
    pub bien: BienPrivadoId,
    pub respuesta: domain::RespuestaCampanaCenso,
    /// Cambios descritos (solo con `cambios`).
    pub detalle: Option<String>,
    pub respondida_en: DateTime<Utc>,
    pub atendida_en: Option<DateTime<Utc>>,
    pub atendida_por: Option<CuentaId>,
}

/// Respuesta con el nombre de la persona y el código del bien (para la administración).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RespuestaCensoListada {
    pub respuesta: RespuestaCenso,
    pub nombre: String,
    pub codigo: String,
}

/// Persistencia de las campañas de actualización del censo.
pub trait RepositorioCampanasCenso: Send {
    /// Guarda una campaña de actualización del censo.
    fn insertar_campana_censo(
        &mut self,
        c: &CampanaCenso,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// Campaña de actualización del censo por su id.
    fn campana_censo(
        &mut self,
        id: domain::CampanaCensoId,
    ) -> impl Future<Output = AppResult<Option<CampanaCenso>>> + Send;

    /// Campañas de la más reciente a la más antigua, con sus contadores.
    fn campanas_censo(
        &mut self,
    ) -> impl Future<Output = AppResult<Vec<ResumenCampanaCenso>>> + Send;

    /// Responsable de cada bien con residentes o, si nadie reside, el representante de los
    /// titulares; adultos con teléfono (función `destinatarios_campana_censo`).
    fn destinatarios_campana_censo(
        &mut self,
        ahora: DateTime<Utc>,
    ) -> impl Future<Output = AppResult<Vec<DestinatarioCampanaCenso>>> + Send;

    /// Guarda la respuesta; una nueva de la misma persona y bien reemplaza la anterior (y vuelve
    /// a quedar sin atender).
    fn guardar_respuesta_censo(
        &mut self,
        r: &RespuestaCenso,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// Respuestas recibidas de la campaña.
    fn respuestas_censo(
        &mut self,
        campana: domain::CampanaCensoId,
    ) -> impl Future<Output = AppResult<Vec<RespuestaCensoListada>>> + Send;

    /// Marca atendida una respuesta con cambios. `false` si no existe o no tiene cambios.
    fn atender_respuesta_censo(
        &mut self,
        campana: domain::CampanaCensoId,
        persona: PersonaId,
        bien: BienPrivadoId,
        por: Option<CuentaId>,
        ahora: DateTime<Utc>,
    ) -> impl Future<Output = AppResult<bool>> + Send;
}
