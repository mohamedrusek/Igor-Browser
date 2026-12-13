# Igor Browser 0.1 DEV BUILD

## Włączenie auto-aktualizacji (raz)
1. Załóż na GitHubie **publiczne** repozytorium, np. `igor-browser`.
2. Wrzuć do niego całą zawartość tego folderu, razem z ukrytym `.github`
   (najprościej przez GitHub Desktop), na gałąź `main`.
3. Zakładka **Actions** — poczekaj na zielony haczyk.
4. Zakładka **Releases** — pobierz `IgorBrowser-Setup.exe` i zainstaluj.

Od tej pory każda zmiana na `main` buduje nową wersję, a przeglądarka sama ją pobiera
i pokazuje niebieską strzałkę w pasku. Kliknięcie instaluje i uruchamia ponownie.
Kto ma dostęp do zapisu w repo, ten może wysłać aktualizację na komputery użytkowników,
więc włącz na koncie 2FA.

## Skróty
Ctrl+T nowa karta · Ctrl+W zamknij · Ctrl+Shift+T przywróć · Ctrl+Tab następna · Ctrl+1..9 wybierz
Ctrl+L adres · Ctrl+D ulubione · Ctrl+J pobrane · Ctrl+, ustawienia

## Budowanie ręczne
`./build.sh` (Linux lub WSL).
