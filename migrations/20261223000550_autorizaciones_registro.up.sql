-- Quién autorizó reabrir el registro o dejar entrar a un asistente tardío.
--
-- La mesa suele operarla un tercero: no autoriza, solo ejecuta lo que ordena la asamblea (quien
-- preside, el administrador…). Por eso el nombre de quien autoriza se escribe cada vez y se guarda
-- aparte de la cuenta que lo registró. Es un historial: solo inserción.
CREATE TABLE autorizaciones_registro (
    id              UUID        PRIMARY KEY,
    tenant_id       UUID        NOT NULL REFERENCES copropiedades (id),
    reunion_id      UUID        NOT NULL,
    -- A quién se dejó entrar tarde; NULL = se reabrió el registro para todos.
    asistente_id    UUID,
    autorizado_por  TEXT        NOT NULL CHECK (char_length(btrim(autorizado_por)) BETWEEN 1 AND 200),
    comentario      TEXT        CHECK (char_length(comentario) BETWEEN 1 AND 500),
    registrada_por  UUID,
    registrada_en   TIMESTAMPTZ NOT NULL,
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, reunion_id) REFERENCES reuniones (tenant_id, id),
    FOREIGN KEY (tenant_id, asistente_id) REFERENCES asistentes (tenant_id, id)
);
CREATE INDEX ix_autorizaciones_registro ON autorizaciones_registro (reunion_id, registrada_en);
CREATE UNIQUE INDEX ux_autorizacion_por_asistente ON autorizaciones_registro (asistente_id)
    WHERE asistente_id IS NOT NULL;
COMMENT ON COLUMN autorizaciones_registro.autorizado_por IS
    'dato_personal: nombre (y cargo) de quien autorizó, escrito por la mesa';
COMMENT ON COLUMN autorizaciones_registro.comentario IS
    'dato_personal: observación libre de la mesa sobre la autorización';
COMMENT ON COLUMN autorizaciones_registro.registrada_por IS
    'Cuenta que operó la mesa: ejecuta, no autoriza';
COMMENT ON COLUMN asistentes.tardio_aprobado_por IS
    'Cuenta con asambleas.conducir que registró al tardío; quien autorizó está en autorizaciones_registro';

ALTER TABLE autorizaciones_registro ENABLE ROW LEVEL SECURITY;
CREATE POLICY aislamiento_tenant ON autorizaciones_registro
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON autorizaciones_registro TO dad_app;
CREATE TRIGGER autorizaciones_registro_solo_insercion
    BEFORE UPDATE OR DELETE ON autorizaciones_registro
    FOR EACH ROW EXECUTE FUNCTION rechazar_modificacion();
