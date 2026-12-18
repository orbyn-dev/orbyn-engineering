; Reproducible NSIS payloads. Tauri includes this file at the top of installer.nsi, before
; any File command. Without this, NSIS records each input file's on-disk mtime in the
; installer and restores it on install, so installer bytes would depend on build time.
; NSIS 3.13 has no compiler-side way to pin the installer/uninstaller build timestamp
; (SOURCE_DATE_EPOCH is only used when building NSIS itself), so installer bytes still
; vary; this hook only removes the input-file mtimes. /Brepro in RUSTFLAGS pins the app
; binaries' PE timestamps and PDB GUIDs.
SetDateSave off
