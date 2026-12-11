PROGRAM := obsbot-meet-se
APP_ID := io.github.obsbot_meet_se
DESKTOP_FILE := $(APP_ID).desktop
PREFIX ?= $(HOME)/.local
CARGO_TARGET_DIR ?= target
BINDIR := $(PREFIX)/bin
APPLICATIONS_DIR := $(PREFIX)/share/applications
ICON_DIR := $(PREFIX)/share/icons/hicolor

.PHONY: build install

build:
	cargo build --locked --release --target-dir "$(CARGO_TARGET_DIR)"

install: build
	sed 's|^Exec=.*|Exec="$(BINDIR)/$(PROGRAM)"|' "$(DESKTOP_FILE)" > "$(CARGO_TARGET_DIR)/$(DESKTOP_FILE)"
	install -Dm755 "$(CARGO_TARGET_DIR)/release/$(PROGRAM)" "$(BINDIR)/$(PROGRAM)"
	install -Dm644 "$(CARGO_TARGET_DIR)/$(DESKTOP_FILE)" "$(APPLICATIONS_DIR)/$(DESKTOP_FILE)"
	install -Dm644 assets/icon/icon.svg "$(ICON_DIR)/scalable/apps/$(APP_ID).svg"
	install -Dm644 assets/icon/icon.png "$(ICON_DIR)/512x512/apps/$(APP_ID).png"
	touch "$(ICON_DIR)"
