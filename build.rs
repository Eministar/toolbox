fn main() {
    // Legt die Windows-App-Runtime neben die .exe, damit nichts installiert werden muss.
    // Nur beim Bauen unter Windows (braucht curl.exe und tar.exe von Windows).
    if cfg!(windows) {
        windows_reactor_setup::as_self_contained();
    }
}
