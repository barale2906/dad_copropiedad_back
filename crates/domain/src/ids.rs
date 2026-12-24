//! Identificadores tipados: impiden pasar un `BienPrivadoId` donde se espera un `PreguntaId`.
//!
//! Todas las entidades usan **UUID v7** (ordenables por tiempo), excepto [`VotoId`], que usa
//! **UUID v4** para no filtrar la hora del voto (secreto del voto).

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! id_entidad {
    ($(#[$meta:meta])* $nombre:ident, $generador:path) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $nombre(Uuid);

        impl $nombre {
            /// Genera un identificador nuevo.
            pub fn nuevo() -> Self {
                Self($generador())
            }

            /// Envuelve un UUID existente (leído de la BD o de la ruta de una petición).
            pub const fn from_uuid(uuid: Uuid) -> Self {
                Self(uuid)
            }

            /// UUID subyacente, para persistirlo o exponerlo en la API.
            pub const fn as_uuid(self) -> Uuid {
                self.0
            }
        }

        impl From<Uuid> for $nombre {
            fn from(uuid: Uuid) -> Self {
                Self(uuid)
            }
        }

        impl From<$nombre> for Uuid {
            fn from(id: $nombre) -> Self {
                id.0
            }
        }

        impl fmt::Display for $nombre {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
    };
}

id_entidad!(
    /// Entidad (empresa) que usa la plataforma; una copropiedad es una entidad con la vertical
    /// PH (ADR 0016). Es la unidad de aislamiento multi-tenant (`tenant_id` + RLS).
    TenantId,
    Uuid::now_v7
);
id_entidad!(
    /// Reunión de asamblea (ordinaria o extraordinaria).
    ReunionId,
    Uuid::now_v7
);
id_entidad!(
    /// Pregunta que se vota en una reunión.
    PreguntaId,
    Uuid::now_v7
);
id_entidad!(
    /// Opción de respuesta de una pregunta.
    OpcionId,
    Uuid::now_v7
);
id_entidad!(
    /// Bien privado o de dominio particular (Ley 675, art. 3): unidad con coeficiente de copropiedad.
    BienPrivadoId,
    Uuid::now_v7
);
id_entidad!(
    /// Persona natural: propietario o apoderado.
    PersonaId,
    Uuid::now_v7
);
id_entidad!(
    /// Asistente de una reunión: la persona que representa uno o varios bienes privados.
    AsistenteId,
    Uuid::now_v7
);
id_entidad!(
    /// Autorregistro de una persona en una asamblea remota o mixta (lo valida la mesa).
    AutorregistroId,
    Uuid::now_v7
);
id_entidad!(
    /// Video de la proyección de una asamblea (un archivo del servidor o una URL definida).
    VideoReunionId,
    Uuid::now_v7
);
id_entidad!(
    /// Autorización para reabrir el registro de una asamblea o dejar entrar a un tardío.
    AutorizacionRegistroId,
    Uuid::now_v7
);
id_entidad!(
    /// Poder con el que un apoderado representa un bien privado en una reunión.
    PoderId,
    Uuid::now_v7
);
id_entidad!(
    /// Punto del orden del día de una reunión.
    PuntoOrdenId,
    Uuid::now_v7
);
id_entidad!(
    /// Periodo de presencia de un asistente (entrada y salida).
    PresenciaId,
    Uuid::now_v7
);
id_entidad!(
    /// Vínculo vigente entre un asistente y un bien privado que representa.
    AsistenteBienId,
    Uuid::now_v7
);
id_entidad!(
    /// Asignación de un rótulo preimpreso a un asistente.
    RotuloId,
    Uuid::now_v7
);
id_entidad!(
    /// Foto del quórum en un momento de la reunión.
    FotoQuorumId,
    Uuid::now_v7
);
id_entidad!(
    /// Participación de un bien privado en una pregunta (una por bien, ver §9 de AGENTS.md).
    ParticipacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Archivo subido a una copropiedad (`archivos`).
    ArchivoId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión de la política de tratamiento de datos de una copropiedad.
    PoliticaTratamientoId,
    Uuid::now_v7
);
id_entidad!(
    /// Autorización de tratamiento de datos de un titular para una finalidad.
    AutorizacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Consulta o reclamo de un titular sobre sus datos (Ley 1581, arts. 14 y 15).
    SolicitudTitularId,
    Uuid::now_v7
);
id_entidad!(
    /// Cuenta global de una persona en la plataforma (inicia sesión una vez, opera en varias PH).
    CuentaId,
    Uuid::now_v7
);
id_entidad!(
    /// Sesión de una cuenta en un dispositivo.
    SesionId,
    Uuid::now_v7
);
id_entidad!(
    /// Rol (plantilla del sistema o propio de una copropiedad).
    RolId,
    Uuid::now_v7
);
id_entidad!(
    /// Asignación de un rol a una cuenta, con vigencia.
    AsignacionRolId,
    Uuid::now_v7
);
id_entidad!(
    /// Organización (empresa o persona natural con RUT) compartida entre copropiedades.
    OrganizacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Contrato de servicio entre una copropiedad y una organización.
    ContratoServicioId,
    Uuid::now_v7
);
id_entidad!(
    /// Solicitud para reclamar la ficha de una organización.
    ReclamacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Agrupación de bienes privados (edificio, torre, etapa, bloque, manzana…).
    AgrupacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión del cuadro de coeficientes de copropiedad.
    CuadroCoeficientesId,
    Uuid::now_v7
);
id_entidad!(
    /// Titularidad de una persona sobre un bien privado, con vigencia.
    TitularidadId,
    Uuid::now_v7
);
id_entidad!(
    /// Asignación de un bien común de uso exclusivo a un bien privado (Ley 675, art. 22).
    UsoExclusivoId,
    Uuid::now_v7
);
id_entidad!(
    /// Punto de atención de la copropiedad (oficina de administración, portería…).
    PuntoAtencionId,
    Uuid::now_v7
);
id_entidad!(
    /// Importación masiva desde un archivo CSV/XLSX.
    ImportacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Residencia de una persona en un bien privado (censo).
    ResidenciaId,
    Uuid::now_v7
);
id_entidad!(
    /// Vehículo registrado en el censo.
    VehiculoId,
    Uuid::now_v7
);
id_entidad!(
    /// Mascota registrada en el censo.
    MascotaId,
    Uuid::now_v7
);
id_entidad!(
    /// Propuesta de cambio del censo (autoservicio).
    CambioCensoId,
    Uuid::now_v7
);
id_entidad!(
    /// Recurso reservable (bien común, parqueadero, agenda de la administración, herramienta).
    RecursoId,
    Uuid::now_v7
);
id_entidad!(
    /// Reserva (o cita) de un recurso.
    ReservaId,
    Uuid::now_v7
);
id_entidad!(
    /// Asignación de un parqueadero a un bien privado.
    AsignacionParqueaderoId,
    Uuid::now_v7
);
id_entidad!(
    /// Sorteo de recursos.
    SorteoId,
    Uuid::now_v7
);
id_entidad!(
    /// Restricción de reservas de un bien privado (mora o sanción).
    RestriccionId,
    Uuid::now_v7
);
id_entidad!(
    /// Cargo pendiente para el futuro módulo de contabilidad.
    CargoId,
    Uuid::now_v7
);
id_entidad!(
    /// Ticket (PQRS o solicitud).
    TicketId,
    Uuid::now_v7
);
id_entidad!(
    /// Mensaje de un ticket (público o nota interna).
    MensajeTicketId,
    Uuid::now_v7
);
id_entidad!(
    /// Categoría de tickets configurable por copropiedad.
    CategoriaTicketId,
    Uuid::now_v7
);
id_entidad!(
    /// Conversación de WhatsApp escalada a la administración.
    ConversacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Pregunta frecuente que responde el chat.
    PreguntaFrecuenteId,
    Uuid::now_v7
);
id_entidad!(
    /// Activo del inventario (equipo, herramienta, mobiliario, dotación).
    ActivoId,
    Uuid::now_v7
);
id_entidad!(
    /// Movimiento de inventario de un activo.
    MovimientoInventarioId,
    Uuid::now_v7
);
id_entidad!(
    /// Plan de mantenimiento preventivo.
    PlanMantenimientoId,
    Uuid::now_v7
);
id_entidad!(
    /// Orden de trabajo de mantenimiento.
    OrdenTrabajoId,
    Uuid::now_v7
);
id_entidad!(
    /// Obligación periódica (certificaciones, renovaciones, inspecciones).
    ObligacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Visita anunciada o pre-autorizada en la portería (plan 05).
    VisitaId,
    Uuid::now_v7
);
id_entidad!(
    /// Paquete, sobre o recibo recibido en la portería.
    CorrespondenciaId,
    Uuid::now_v7
);
id_entidad!(
    /// Novedad de la minuta digital de portería.
    NovedadMinutaId,
    Uuid::now_v7
);
id_entidad!(
    /// Dispositivo de la app móvil registrado para notificaciones push.
    DispositivoPushId,
    Uuid::now_v7
);
id_entidad!(
    /// Punto de acceso (portería peatonal, vehicular, gimnasio…).
    PuntoAccesoId,
    Uuid::now_v7
);
id_entidad!(
    /// Puente de acceso instalado en la copropiedad (equipo en sitio).
    PuenteId,
    Uuid::now_v7
);
id_entidad!(
    /// Dispositivo de acceso conectado a un puente (torniquete, lector, cámara…).
    DispositivoAccesoId,
    Uuid::now_v7
);
id_entidad!(
    /// Credencial de acceso (tarjeta, PIN, QR, placa, referencia biométrica).
    CredencialId,
    Uuid::now_v7
);
id_entidad!(
    /// Autorización de acceso (quién, dónde y cuándo).
    AutorizacionAccesoId,
    Uuid::now_v7
);
id_entidad!(
    /// Evento de acceso reportado por la portería o un puente.
    EventoAccesoId,
    Uuid::now_v7
);
id_entidad!(
    /// Consentimiento biométrico de una persona (Ley 1581 de 2012).
    ConsentimientoBiometricoId,
    Uuid::now_v7
);
id_entidad!(
    /// Campaña de actualización de datos del censo por WhatsApp.
    CampanaCensoId,
    Uuid::now_v7
);
id_entidad!(
    /// Comunicado de la administración (cartelera digital).
    ComunicadoId,
    Uuid::now_v7
);
id_entidad!(
    /// Anunciante del directorio y de la publicidad (plataforma, plan 08).
    AnuncianteId,
    Uuid::now_v7
);
id_entidad!(
    /// Reseña de un residente sobre un anunciante del directorio.
    ResenaId,
    Uuid::now_v7
);
id_entidad!(
    /// Búsqueda de un proveedor hecha por un residente (chat o app), con su autorización de
    /// contacto si la dio.
    SolicitudProveedorId,
    Uuid::now_v7
);
id_entidad!(
    /// Campaña de publicidad de un anunciante (plataforma).
    CampanaId,
    Uuid::now_v7
);
id_entidad!(
    /// Creativo (pieza) de una campaña de publicidad.
    CreativoId,
    Uuid::now_v7
);
id_entidad!(
    /// Liquidación de pauta de un anunciante en un periodo.
    LiquidacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Reporte de un anuncio hecho por un residente.
    ReportePublicidadId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión de la política de tratamiento de la plataforma para la finalidad `publicidad`.
    PoliticaPublicidadId,
    Uuid::now_v7
);
id_entidad!(
    /// Identificador de un voto. **Siempre UUID v4**: un v7 revelaría la hora de emisión.
    VotoId,
    Uuid::new_v4
);

id_entidad!(
    /// Cuenta del plan de cuentas de una entidad.
    CuentaContableId,
    Uuid::now_v7
);
id_entidad!(
    /// Centro de costo de una entidad.
    CentroCostoId,
    Uuid::now_v7
);
id_entidad!(
    /// Periodo contable (mes, o 13 = cierre anual).
    PeriodoContableId,
    Uuid::now_v7
);
id_entidad!(
    /// Solicitud de reapertura de un periodo contable cerrado.
    ReaperturaPeriodoId,
    Uuid::now_v7
);
id_entidad!(
    /// Tipo de comprobante contable (recibo de caja, egreso, nota…).
    TipoComprobanteId,
    Uuid::now_v7
);
id_entidad!(
    /// Comprobante contable (asiento de partida doble).
    ComprobanteId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión de una regla de contabilización de un evento.
    ReglaContabilizacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Plantilla contable editable (estándar de la plataforma o de una firma contable).
    PlantillaContableId,
    Uuid::now_v7
);
id_entidad!(
    /// Rubro de un estado financiero (agrupa cuentas por prefijo).
    RubroEstadoFinancieroId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión de una nota a los estados financieros.
    NotaEstadosId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión de la configuración contable de una entidad.
    ConfiguracionContableId,
    Uuid::now_v7
);
id_entidad!(
    /// Cuenta de tesorería (banco, caja o fondo).
    CuentaTesoreriaId,
    Uuid::now_v7
);
id_entidad!(
    /// Recibo de caja (dinero que entra).
    ReciboCajaId,
    Uuid::now_v7
);
id_entidad!(
    /// Comprobante de egreso (dinero que sale).
    EgresoId,
    Uuid::now_v7
);
id_entidad!(
    /// Factura de un proveedor (cuenta por pagar).
    FacturaProveedorId,
    Uuid::now_v7
);
id_entidad!(
    /// Factura de venta (cuenta por cobrar).
    FacturaVentaId,
    Uuid::now_v7
);
id_entidad!(
    /// Producto o servicio del catálogo de facturación.
    ItemFacturacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Certificado de firma (.p12) cargado por una entidad.
    CertificadoFirmaId,
    Uuid::now_v7
);
id_entidad!(
    /// Documento del set de pruebas enviado a la DIAN.
    EnvioSetPruebasId,
    Uuid::now_v7
);
id_entidad!(
    /// Aplicación de un recibo a un documento por cobrar.
    AplicacionPagoId,
    Uuid::now_v7
);
id_entidad!(
    /// Extracto bancario importado.
    ExtractoBancarioId,
    Uuid::now_v7
);
id_entidad!(
    /// Movimiento de un extracto bancario.
    MovimientoExtractoId,
    Uuid::now_v7
);
id_entidad!(
    /// Conciliación (o su deshacer) entre el extracto y los libros.
    ConciliacionId,
    Uuid::now_v7
);
id_entidad!(
    /// Evento recibido de la pasarela de pagos.
    EventoPasarelaId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión de un concepto de retención del catálogo de la plataforma.
    ConceptoRetencionId,
    Uuid::now_v7
);

id_entidad!(
    /// Módulo de contribución de una copropiedad mixta (Ley 675, art. 29).
    ModuloContribucionId,
    Uuid::now_v7
);
id_entidad!(
    /// Concepto de cobro de la cartera de la PH (expensa ordinaria, fondo, multa…).
    ConceptoCobroId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión de la política de cartera de la PH.
    PoliticaCarteraId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión del presupuesto anual de la PH.
    PresupuestoId,
    Uuid::now_v7
);
id_entidad!(
    /// Rubro de un presupuesto.
    RubroPresupuestoId,
    Uuid::now_v7
);
id_entidad!(
    /// Cuota extraordinaria aprobada por la asamblea.
    CuotaExtraordinariaId,
    Uuid::now_v7
);
id_entidad!(
    /// Liquidación mensual de expensas.
    LiquidacionExpensasId,
    Uuid::now_v7
);
id_entidad!(
    /// Obligación de cobro de un bien privado (un concepto de un periodo; tabla `obligaciones`).
    ObligacionCobroId,
    Uuid::now_v7
);
id_entidad!(
    /// Cuenta de cobro de un bien privado en una liquidación.
    CuentaCobroId,
    Uuid::now_v7
);
id_entidad!(
    /// Ajuste (nota crédito o pronto pago) de una obligación.
    AjusteObligacionId,
    Uuid::now_v7
);

id_entidad!(
    /// Tasa de referencia (interés bancario corriente) del catálogo de la plataforma.
    TasaReferenciaId,
    Uuid::now_v7
);
id_entidad!(
    /// Causación mensual de intereses de mora de la PH.
    CausacionMoraId,
    Uuid::now_v7
);
id_entidad!(
    /// Acuerdo de pago de un bien privado.
    AcuerdoPagoId,
    Uuid::now_v7
);
id_entidad!(
    /// Certificado de cartera emitido (paz y salvo o deuda).
    CertificadoCarteraId,
    Uuid::now_v7
);

id_entidad!(
    /// Versión del perfil tributario de una entidad.
    PerfilTributarioId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión de una tarifa de IVA del catálogo de la plataforma.
    TarifaIvaId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión de una tarifa de ICA (municipio y actividad) del catálogo de la plataforma.
    TarifaIcaId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión de un formato de información exógena (año y código).
    FormatoExogenaId,
    Uuid::now_v7
);
id_entidad!(
    /// Resolución de numeración de la DIAN de una entidad.
    ResolucionNumeracionId,
    Uuid::now_v7
);
id_entidad!(
    /// Documento electrónico (factura, nota o documento soporte).
    DocumentoElectronicoId,
    Uuid::now_v7
);
id_entidad!(
    /// Factura electrónica recibida de un proveedor (buzón).
    FacturaRecibidaId,
    Uuid::now_v7
);
id_entidad!(
    /// Generación de un formato de información exógena.
    GeneracionExogenaId,
    Uuid::now_v7
);
id_entidad!(
    /// Beneficiario final de una entidad (RUB).
    BeneficiarioFinalId,
    Uuid::now_v7
);

id_entidad!(
    /// Producto del catálogo comercial de la plataforma (plan 19).
    ProductoPlataformaId,
    Uuid::now_v7
);
id_entidad!(
    /// Suscripción de una entidad a la plataforma.
    SuscripcionId,
    Uuid::now_v7
);
id_entidad!(
    /// Línea (producto contratado) de una suscripción.
    LineaSuscripcionId,
    Uuid::now_v7
);
id_entidad!(
    /// Corte de cobro de una suscripción o de una liquidación de publicidad.
    CorteFacturacionId,
    Uuid::now_v7
);

id_entidad!(
    /// Versión de un parámetro del catálogo laboral de la plataforma (plan 16).
    ParametroLaboralId,
    Uuid::now_v7
);
id_entidad!(
    /// Administradora de la seguridad social (EPS, AFP, cesantías, caja o ARL).
    AdministradoraId,
    Uuid::now_v7
);
id_entidad!(
    /// Empleado de una entidad (una persona del tenant).
    EmpleadoId,
    Uuid::now_v7
);
id_entidad!(
    /// Contrato laboral de un empleado.
    ContratoLaboralId,
    Uuid::now_v7
);
id_entidad!(
    /// Versión (condiciones desde una fecha) de un contrato laboral.
    VersionContratoId,
    Uuid::now_v7
);
id_entidad!(
    /// Periodo de nómina (mes o quincena) de una entidad.
    PeriodoNominaId,
    Uuid::now_v7
);
id_entidad!(
    /// Novedad de nómina (horas, días o valores de un contrato).
    NovedadNominaId,
    Uuid::now_v7
);
id_entidad!(
    /// Liquidación de un contrato en un periodo de nómina.
    LiquidacionNominaId,
    Uuid::now_v7
);
id_entidad!(
    /// Deducción de la retención en la fuente declarada por un empleado.
    DeduccionRetencionId,
    Uuid::now_v7
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voto_usa_uuid_v4_y_entidades_v7() {
        assert_eq!(VotoId::nuevo().as_uuid().get_version_num(), 4);
        assert_eq!(PreguntaId::nuevo().as_uuid().get_version_num(), 7);
        assert_eq!(TenantId::nuevo().as_uuid().get_version_num(), 7);
    }
}
