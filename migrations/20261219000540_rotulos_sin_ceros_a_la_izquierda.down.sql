-- Solo se retira la restricción: los ceros que se quitaron no se pueden reconstruir.
ALTER TABLE rotulos DROP CONSTRAINT ck_rotulo_numerico_sin_ceros;
