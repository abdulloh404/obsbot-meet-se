PROGRAM := obsbot-meet-se
APP_ID := io.github.obsbot_meet_se
DESKTOP_FILE := $(APP_ID).desktop
PREFIX ?= $(HOME)/.local
CARGO_TARGET_DIR ?= target
BINDIR := $(PREFIX)/bin
APPLICATIONS_DIR := $(PREFIX)/share/applications
ICON_DIR := $(PREFIX)/share/icons/hicolor
APP_ICON := $(ICON_DIR)/scalable/apps/$(APP_ID).svg

.PHONY: build run frontend-build backend-build install

build: backend-build

backend-build: frontend-build
	cargo build --locked --release --target-dir "$(CARGO_TARGET_DIR)"

frontend-build:
	npm ci --prefix frontend --no-audit --no-fund
	npm run build --prefix frontend

run: frontend-build
	cargo build --locked --target-dir "$(CARGO_TARGET_DIR)"
	"$(CARGO_TARGET_DIR)/debug/$(PROGRAM)"

install: build
	sed -e 's|^Exec=.*|Exec="$(BINDIR)/$(PROGRAM)"|' -e 's|^Icon=.*|Icon=$(APP_ICON)|' "$(DESKTOP_FILE)" > "$(CARGO_TARGET_DIR)/$(DESKTOP_FILE)"
	install -Dm755 "$(CARGO_TARGET_DIR)/release/$(PROGRAM)" "$(BINDIR)/$(PROGRAM)"
	install -Dm644 assets/icon/icon.svg "$(APP_ICON)"
	install -Dm644 assets/icon/icon.png "$(ICON_DIR)/512x512/apps/$(APP_ID).png"
	touch "$(ICON_DIR)"
	install -Dm644 "$(CARGO_TARGET_DIR)/$(DESKTOP_FILE)" "$(APPLICATIONS_DIR)/$(DESKTOP_FILE)"
