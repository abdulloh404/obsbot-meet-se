PROGRAM := obsbot-meet-se
DESKTOP_FILE := io.github.obsbot_meet_se.desktop
PREFIX ?= $(HOME)/.local
CARGO_TARGET_DIR ?= target
BINDIR := $(PREFIX)/bin
APPLICATIONS_DIR := $(PREFIX)/share/applications

.PHONY: build install

build:
	cargo build --locked --release --target-dir "$(CARGO_TARGET_DIR)"

install: build
	sed 's|^Exec=.*|Exec="$(BINDIR)/$(PROGRAM)"|' "$(DESKTOP_FILE)" > "$(CARGO_TARGET_DIR)/$(DESKTOP_FILE)"
	install -Dm755 "$(CARGO_TARGET_DIR)/release/$(PROGRAM)" "$(BINDIR)/$(PROGRAM)"
	install -Dm644 "$(CARGO_TARGET_DIR)/$(DESKTOP_FILE)" "$(APPLICATIONS_DIR)/$(DESKTOP_FILE)"
