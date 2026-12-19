-- Poderes con el soporte entregado aparte (en físico o por WhatsApp): la mesa no frena la fila
-- esperando el archivo; el poder queda `pendiente` de verificar y se marca que el soporte no
-- está adjunto en el sistema.
ALTER TABLE poderes
    ADD COLUMN soporte_aparte BOOLEAN NOT NULL DEFAULT FALSE,
    ADD CONSTRAINT ck_poder_soporte_aparte CHECK (NOT (soporte_aparte AND soporte_archivo_id IS NOT NULL));
COMMENT ON COLUMN poderes.soporte_aparte IS
    'TRUE = el soporte del poder se entregó en físico o por WhatsApp y no está adjunto; excluyente con soporte_archivo_id';
