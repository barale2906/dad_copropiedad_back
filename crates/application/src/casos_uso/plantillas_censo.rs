//! Plantillas XLSX del censo, de mascotas y de vehículos. Llevan una hoja con los códigos de los
//! bienes privados de la copropiedad, que la hoja para llenar ofrece como lista desplegable: así
//! no se digitan. La agrupación y el número se llenan solos a partir del código y la importación
//! comprueba que sigan siendo los de ese bien.

use std::collections::BTreeMap;

use domain::orden_natural::clave_natural;
use domain::{
    CalidadResidencia, EspecieMascota, Permiso, TipoDocumento, TipoVehiculo,
    importacion::{
        censo::COLUMNAS_CENSO, mascotas::COLUMNAS_MASCOTAS, planilla::MAXIMO_FILAS_CENSO,
        vehiculos::COLUMNAS_VEHICULOS,
    },
};

use crate::{
    AppResult, Contexto,
    casos_uso::importacion_comun::contar,
    puertos::{
        GeneradorPlanillas, RepositorioBienesPrivados, Transaccion, UnidadDeTrabajo,
        planillas::{BienAyuda, ColumnaPlantilla, LibroPlantilla, TipoColumna},
    },
};

/// Qué plantilla se descarga.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlantillaCenso {
    Censo,
    Mascotas,
    Vehiculos,
}

impl PlantillaCenso {
    fn hoja(self) -> &'static str {
        match self {
            Self::Censo => "censo",
            Self::Mascotas => "mascotas",
            Self::Vehiculos => "vehiculos",
        }
    }

    fn columnas(self) -> Vec<ColumnaPlantilla> {
        let nombres: &[&'static str] = match self {
            Self::Censo => &COLUMNAS_CENSO,
            Self::Mascotas => &COLUMNAS_MASCOTAS,
            Self::Vehiculos => &COLUMNAS_VEHICULOS,
        };
        nombres.iter().map(|n| columna(self, n)).collect()
    }
}

fn si_no() -> TipoColumna {
    TipoColumna::Opciones(vec!["si", "no"])
}

/// Tipo de cada columna y qué se escribe en ella.
fn columna(plantilla: PlantillaCenso, nombre: &'static str) -> ColumnaPlantilla {
    use TipoColumna as T;
    let (tipo, ayuda) = match nombre {
        "codigo" => (
            T::CodigoBien,
            "Elija el bien privado en la lista (hoja «Códigos»).",
        ),
        "agrupacion" => (T::AgrupacionDelBien, "Se llena sola con el código."),
        "numero" => (T::NumeroDelBien, "Se llena solo con el código."),
        "nombre" if plantilla == PlantillaCenso::Mascotas => {
            (T::Libre, "Obligatorio. Nombre de la mascota.")
        }
        "nombre" => (T::Libre, "Obligatorio. Nombre completo de la persona."),
        "tipo_documento" => (
            T::Opciones(TipoDocumento::TODOS.iter().map(|t| t.as_str()).collect()),
            "Tipo de documento.",
        ),
        "documento" => (T::Texto, "Obligatorio. Sin puntos ni espacios."),
        "telefono" => (T::Texto, "Con indicativo del país: 573001234567."),
        "correo" => (T::Libre, "Correo electrónico."),
        "propietario" => (si_no(), "¿Es propietaria del bien?"),
        "porcentaje" => (
            T::Libre,
            "Solo propietarios. Obligatorio si el bien tiene varios.",
        ),
        "residente" => (si_no(), "¿Vive en el bien?"),
        "calidad" => (
            T::Opciones(
                CalidadResidencia::TODOS
                    .iter()
                    .map(|c| c.as_str())
                    .collect(),
            ),
            "Obligatoria si reside y no es propietaria. «tenedor» es el arrendatario.",
        ),
        "principal" => (si_no(), "Una sola persona principal (encargada) por bien."),
        "especie" => (
            T::Opciones(EspecieMascota::TODOS.iter().map(|e| e.as_str()).collect()),
            "Obligatoria.",
        ),
        "raza" => (T::Libre, "Raza."),
        "potencialmente_peligrosa" => (si_no(), "¿Es de manejo especial (Ley 1801 de 2016)?"),
        "vacunas_vencen" => (T::Fecha, "Vencimiento de las vacunas (AAAA-MM-DD)."),
        "poliza_numero" => (T::Texto, "Número de la póliza de responsabilidad civil."),
        "poliza_vence" => (T::Fecha, "Vencimiento de la póliza (AAAA-MM-DD)."),
        "esterilizada" => (si_no(), "¿Está esterilizada?"),
        "tipo" => (
            T::Opciones(TipoVehiculo::TODOS.iter().map(|t| t.as_str()).collect()),
            "Obligatorio.",
        ),
        "placa" => (T::Texto, "Obligatoria para carros y motos: ABC123."),
        "marca" => (T::Libre, "Marca."),
        "color" => (T::Libre, "Color."),
        "documento_responsable" => (
            T::Texto,
            "Documento del propietario o residente del bien a quien pertenece.",
        ),
        _ => (T::Libre, ""),
    };
    ColumnaPlantilla {
        nombre,
        tipo,
        ayuda,
    }
}

/// Bienes activos para la hoja de códigos, ordenados por agrupación y número.
async fn bienes_en<T>(tx: &mut T) -> AppResult<Vec<BienAyuda>>
where
    T: RepositorioBienesPrivados,
{
    let agrupaciones: BTreeMap<_, _> = tx
        .agrupaciones()
        .await?
        .into_iter()
        .map(|a| (a.id, a.codigo.as_str().to_owned()))
        .collect();
    let mut bienes: Vec<BienAyuda> = tx
        .todos_los_bienes()
        .await?
        .into_iter()
        .filter(|b| b.activo)
        .map(|b| BienAyuda {
            codigo: b.codigo.as_str().to_owned(),
            agrupacion: b.agrupacion_id.and_then(|a| agrupaciones.get(&a).cloned()),
            numero: b.numero.map(|n| n.as_str().to_owned()),
            tipo: b.tipo.as_str(),
        })
        .collect();
    // Orden natural: 101, 102, …, 1001, y las letras antes que los números.
    let natural = |t: &Option<String>| t.as_deref().map(clave_natural);
    bienes.sort_by_cached_key(|b| {
        (
            natural(&b.agrupacion),
            natural(&b.numero),
            clave_natural(&b.codigo),
        )
    });
    Ok(bienes)
}

/// Genera la plantilla XLSX con los códigos de la copropiedad.
///
/// # Errors
///
/// [`crate::AppError::SinPermiso`] sin `importaciones.ejecutar`.
pub async fn generar_plantilla<U, G>(
    unidad: &U,
    generador: &G,
    ctx: &Contexto,
    plantilla: PlantillaCenso,
) -> AppResult<Vec<u8>>
where
    U: UnidadDeTrabajo,
    U::Transaccion: RepositorioBienesPrivados,
    G: GeneradorPlanillas,
{
    ctx.exigir(Permiso::ImportacionesEjecutar)?;
    let mut tx = unidad.iniciar(ctx).await?;
    let bienes = bienes_en(&mut tx).await?;
    tx.confirmar().await?;
    generador.generar(&LibroPlantilla {
        hoja: plantilla.hoja(),
        columnas: plantilla.columnas(),
        bienes,
        filas: contar(MAXIMO_FILAS_CENSO),
    })
}
