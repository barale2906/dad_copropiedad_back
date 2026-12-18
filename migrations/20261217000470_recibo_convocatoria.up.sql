-- Recibo de la convocatoria por correo: cada correo lleva un enlace personal («Confirmo que la
-- recibí»). El correo no tiene acuse de lectura; esta constancia es la prueba de que la persona
-- la recibió y la atendió. Solo se guarda el hash del token (como la papeleta).
--
-- Una fila por correo enviado (`outbox_id`): un reenvío crea otro enlace y los anteriores
-- siguen valiendo. `confirmado_en` se fija una sola vez, la primera que se abre el enlace.
CREATE TABLE recibos_convocatoria (
    outbox_id     BIGINT      PRIMARY KEY,
    tenant_id     UUID        NOT NULL REFERENCES copropiedades (id),
    reunion_id    UUID        NOT NULL,
    persona_id    UUID        NOT NULL,
    token_hash    BYTEA       NOT NULL UNIQUE,
    creado_en     TIMESTAMPTZ NOT NULL DEFAULT now(),
    confirmado_en TIMESTAMPTZ,
    FOREIGN KEY (tenant_id, reunion_id) REFERENCES reuniones (tenant_id, id),
    FOREIGN KEY (tenant_id, persona_id) REFERENCES personas (tenant_id, id)
);
CREATE INDEX ix_recibos_convocatoria_persona
    ON recibos_convocatoria (tenant_id, reunion_id, persona_id);

ALTER TABLE recibos_convocatoria ENABLE ROW LEVEL SECURITY;
CREATE POLICY aislamiento_tenant ON recibos_convocatoria
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());

-- Solo se puede fijar `confirmado_en`; nada más cambia ni se borra.
GRANT SELECT, INSERT ON recibos_convocatoria TO dad_app;
GRANT UPDATE (confirmado_en) ON recibos_convocatoria TO dad_app;
