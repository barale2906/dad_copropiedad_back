# =====================================================================
# DAD_COPROPIEDAD · Backend (Rust)
# Uso: `make` o `make help` lista los comandos disponibles.
# =====================================================================

# Variables de .env (solo para los comandos de Docker; Cargo y sqlx-cli leen .env por sí mismos)
-include .env
POSTGRES_USER ?= dad
POSTGRES_DB   ?= dad_copropiedad
NOMBRE        ?=

COMPOSE := docker compose
CARGO   := cargo

SHELL := /bin/bash
.DEFAULT_GOAL := help
.PHONY: help herramientas env setup iniciar \
	    up down reiniciar-bd ps logs psql \
	    api gateway dev superusuario \
	    check fmt fmt-check lint test test-rapido cov verificar doc doc-items doc-abrir openapi guia-endpoints \
	    migrar migracion revertir migraciones sqlx-prepare \
	    deny audit build release limpiar limpiar-viejo tamano

help: ## Muestra esta ayuda
	@awk 'BEGIN {FS = ":.*##"} \
	    /^##@/ { printf "\n\033[1m%s\033[0m\n", substr($$0, 5) } \
	    /^[a-zA-Z_-]+:.*##/ { printf "  \033[36m%-16s\033[0m %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

##@ Inicio del proyecto
herramientas: ## Instala las herramientas de desarrollo (sqlx-cli, nextest, bacon, deny, audit, llvm-cov, sweep)
	@if command -v cargo-binstall >/dev/null 2>&1; then \
	    $(CARGO) binstall -y sqlx-cli cargo-nextest bacon cargo-deny cargo-audit cargo-llvm-cov cargo-sweep; \
	else \
	    $(CARGO) install sqlx-cli --no-default-features --features rustls,postgres; \
	    $(CARGO) install --locked cargo-nextest bacon cargo-deny cargo-audit cargo-llvm-cov cargo-sweep; \
	fi

env: ## Crea .env a partir de .env.example (no sobrescribe uno existente)
	@if [ -f .env ]; then echo ".env ya existe (no se modifica)"; \
	else cp .env.example .env && echo ".env creado desde .env.example"; fi

setup: env up migrar ## Primer arranque: .env + contenedores + migraciones
	@echo "Listo. Ejecuta 'make iniciar' (API y gateway juntos)."

# Se compila antes para que las dos salidas no se mezclen durante la compilación. En Unix `cargo run`
# se reemplaza por el binario, así que `kill` llega directo a la API y al gateway.
iniciar: env up migrar ## Inicia todo en una terminal: contenedores, migraciones, API y gateway (Ctrl+C detiene ambos)
	@for p in $(or $(APP_PORT),8080) $(or $(GATEWAY_PORT),8081); do \
	    if (exec 3<>/dev/tcp/127.0.0.1/$$p) 2>/dev/null; then \
	        echo "El puerto $$p ya está en uso (¿quedó otro 'make api' o 'make gateway' corriendo?):"; \
	        ss -ltnp "sport = :$$p"; exit 1; \
	    fi; \
	done
	$(CARGO) build -p api --bin dad_copropiedad_api
	$(CARGO) build -p gateway --bin dad_copropiedad_gateway
	@trap 'kill $$(jobs -p) 2>/dev/null; wait' EXIT; \
	trap 'exit 0' INT TERM; \
	$(CARGO) api & \
	$(CARGO) gateway & \
	wait -n

##@ Contenedores (PostgreSQL 18 + Mailpit)
up: ## Levanta los contenedores y espera a que estén sanos
	$(COMPOSE) up -d --wait

down: ## Detiene los contenedores (conserva los datos)
	$(COMPOSE) down

reiniciar-bd: ## BORRA los volúmenes y recrea la infraestructura (pide confirmación)
	@read -p "Se borrarán TODOS los datos locales de PostgreSQL. ¿Continuar? [s/N] " r; \
	[ "$$r" = "s" ] || { echo "Cancelado"; exit 1; }
	$(COMPOSE) down -v
	$(COMPOSE) up -d --wait
	sqlx migrate run

ps: ## Estado de los contenedores
	$(COMPOSE) ps

logs: ## Logs de los contenedores en vivo
	$(COMPOSE) logs -f

psql: ## Consola psql como dueño del esquema
	$(COMPOSE) exec postgres psql -U $(POSTGRES_USER) -d $(POSTGRES_DB)


##@ Ejecución
api: ## Ejecuta la API REST/WebSocket (:8080; migra si RUN_MIGRATIONS=true)
	$(CARGO) api

gateway: ## Ejecuta el gateway de WhatsApp (:8081)
	$(CARGO) gateway

superusuario: ## Crea el primer superusuario: make superusuario USUARIO=admin CORREO=a@b.co (pide la contraseña)
	@[ -n "$(USUARIO)" ] || { echo "Uso: make superusuario USUARIO=<usuario> CORREO=<correo> [NOMBRE=...]"; exit 1; }
	@read -s -p "Contraseña del superusuario (mín. 10 caracteres): " clave; echo; \
	DAD_ADMIN_CONTRASENA="$$clave" $(CARGO) run -q --bin dad_admin -- crear-superusuario \
	    --usuario "$(USUARIO)" $(if $(CORREO),--correo "$(CORREO)") --nombre "$(or $(NOMBRE),$(USUARIO))"

dev: ## Revisión continua al guardar (bacon)
	bacon

##@ Calidad
check: ## Compila rápido sin generar binarios
	$(CARGO) check --workspace --all-targets

fmt: ## Formatea el código
	$(CARGO) fmt --all

fmt-check: ## Verifica el formato sin modificar archivos
	$(CARGO) fmt --all --check

lint: ## Clippy estricto (-D warnings)
	$(CARGO) lint

test: ## Todas las pruebas, incluidos los ejemplos de la documentación (las de esquema requieren 'make up')
	$(CARGO) pruebas
	$(CARGO) test --workspace --doc

test-rapido: ## Solo pruebas sin base de datos (dominio y aplicación)
	$(CARGO) nextest run -p domain -p application

cov: ## Reporte de cobertura HTML (target/llvm-cov/html/index.html)
	$(CARGO) cov

verificar: fmt-check lint test ## Lo que debe pasar antes de dar una tarea por terminada

##@ Documentación
doc: doc-items ## Genera la documentación del código (rustdoc) sin advertencias → target/doc
	RUSTDOCFLAGS="-D warnings" $(CARGO) doc --workspace --no-deps

# `missing_docs` no permite excluir campos ni variantes: se corre como aviso y se rechaza solo lo
# que AGENTS.md §7 exige (todo ítem `pub` con `///`; campos y variantes cuando no son evidentes).
doc-items: ## Falla si algún ítem público (fn, trait, struct, enum, const, módulo) no tiene `///`
	@faltan=$$($(CARGO) clippy --workspace --lib --bins --quiet -- -W missing_docs 2>&1 \
	    | grep -A1 -E '^warning: missing documentation for ' \
	    | grep -vE '^--$$' | paste - - \
	    | grep -vE 'for (a struct field|a variant)[[:space:]]' \
	    | sed -E 's/^warning: //; s/[[:space:]]+-->[[:space:]]+/ → /'); \
	if [ -n "$$faltan" ]; then echo "Ítems públicos sin documentar:"; echo "$$faltan"; exit 1; fi

doc-abrir: ## Genera y abre la documentación en el navegador
	RUSTDOCFLAGS="-D warnings" $(CARGO) doc --workspace --no-deps --open

openapi: ## Regenera el contrato apps/api/openapi.json tras cambiar rutas o DTOs (revisar el diff)
	ACTUALIZAR_OPENAPI=1 $(CARGO) nextest run -p api --test integracion contrato_openapi

guia-endpoints: ## Regenera docs/guia-frontend-endpoints.md (índice del contrato para el frontend)
	python3 scripts/indice_endpoints.py

##@ Base de datos (migraciones con DATABASE_URL = dueño del esquema)
migrar: ## Aplica las migraciones pendientes
	sqlx migrate run

migracion: ## Crea una migración reversible: make migracion NOMBRE=agregar_poderes
	@[ -n "$(NOMBRE)" ] || { echo "Uso: make migracion NOMBRE=<nombre>"; exit 1; }
	sqlx migrate add -r $(NOMBRE)

revertir: ## Revierte la última migración
	sqlx migrate revert

migraciones: ## Lista migraciones aplicadas y pendientes
	sqlx migrate info

sqlx-prepare: ## Regenera .sqlx/ (consultas offline) tras cambiar query!
	$(CARGO) sqlx prepare --workspace -- --all-targets

##@ Seguridad
deny: ## Licencias, fuentes y vulnerabilidades de dependencias
	$(CARGO) deny check

audit: ## Auditoría RustSec de dependencias
	$(CARGO) audit

##@ Compilación
build: ## Compila en modo desarrollo
	$(CARGO) build --workspace

release: ## Compila binarios optimizados (target/release)
	$(CARGO) build --workspace --release

limpiar: ## Borra artefactos de compilación (target/); la siguiente compilación parte de cero
	$(CARGO) clean

DIAS ?= 7
limpiar-viejo: ## Borra de target/ lo que no se usó en DIAS días (7 por defecto); conserva lo reciente
	@command -v cargo-sweep >/dev/null || { echo "Falta cargo-sweep: make herramientas"; exit 1; }
	$(CARGO) sweep --time $(DIAS)
	@du -sh target 2>/dev/null || true

tamano: ## Muestra cuánto ocupa target/ por carpeta
	@du -sh target target/* 2>/dev/null | sort -h
