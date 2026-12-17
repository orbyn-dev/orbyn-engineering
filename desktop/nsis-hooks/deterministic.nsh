; Reproducible NSIS payloads. Tauri includes this file at the top of installer.nsi, before
; any File command. Without this, NSIS records each input file's on-disk mtime in the
; installer and restores it on install, so installer bytes would depend on build time.
; The compiler's own timestamp is pinned by SOURCE_DATE_EPOCH (NSIS 3.13), and the
; installer/uninstaller PE timestamps and PDB GUIDs by /Brepro in RUSTFLAGS.
SetDateSave off
