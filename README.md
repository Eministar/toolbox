# Toolbox

Windows-11-Toolbox in Rust mit WinUI 3 (`windows-reactor`, Preview).

## Starten

1. Rust installieren: https://rustup.rs (die angebotenen Visual Studio Build Tools mitinstallieren).
2. In diesem Ordner: `cargo run --release`
   Der erste Build lädt die Windows App Runtime herunter und dauert einige Minuten.

Die .exe liegt in `target\release` und braucht die Dateien und Unterordner daneben.

## Bedienung

- **Zwischenablage:** die letzten 50 Texte, nur im Arbeitsspeicher. Anklicken kopiert.
- **Emojis / Unicode:** deutsch oder englisch suchen, auch `U+2500`. Anklicken kopiert.
- **Meine Sammlung:** Trennzeichen und anderes speichern.
- **Audio-Rekorder:** Mikrofon oder PC-Ton als WAV, MP3 oder OGG nach `Musik\Toolbox`.
- **Textbausteine:** Kürzel in einem beliebigen Programm tippen, z. B. `;mail`.
- **Strg+Alt+Leertaste:** Toolbox nach vorne holen.

- **Schließen (X):** Die Toolbox läuft im Symbol neben der Uhr weiter. Rechtsklick → Beenden.
- **Einstellungen:** Autostart, Updates.

In Programmen, die als Administrator laufen, funktionieren die Textbausteine nicht.

## Releases und Auto-Updater

1. Projekt in ein **öffentliches** GitHub-Repo hochladen (Branch `main`).
2. GitHub Actions baut bei jedem Push den Installer (unter Actions → Artifacts).
3. Neue Version veröffentlichen: `git tag v1.0.0` und `git push origin v1.0.0`.
4. `Toolbox-Setup.exe` aus dem Release installieren. Ab dann aktualisiert sie sich selbst.

Der Updater lädt nur aus diesem Repo und prüft die SHA-256-Summe, die GitHub angibt.
Wer in das Repo schreiben kann, kann also Updates verteilen: GitHub-Konto mit 2FA schützen.
Der Installer ist nicht signiert, Windows SmartScreen warnt beim ersten Start.

Gespeichert wird in `%APPDATA%\Toolbox\data.json`. Keine Passwörter als Textbaustein ablegen,
die Datei ist unverschlüsselt.

MP3 mit LAME (LGPL), OGG mit libvorbis (BSD).
Deutsche Zeichennamen: Unicode CLDR (Unicode License).
