-- La mesa corrige los datos de un registro adelantado pendiente (un documento o un celular mal
-- escritos) antes de aprobarlo. Solo esas cuatro columnas; el estado y su trazabilidad siguen
-- cambiando únicamente al aprobar o rechazar.
GRANT UPDATE (nombre, documento, telefono, correo) ON autorregistros_asamblea TO dad_app;
