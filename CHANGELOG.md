# Journal des modifications / Changelog

## 0.3.2-beta.1 — 2026-12-12 — Diagnostic OBD, assistant IA, mise à jour automatique

### Ajouté
- **Diagnostic OBD (ELM327)** : lecture des codes défaut, du voyant moteur, des données figées et du VIN par port série (USB, Bluetooth classique), Wi-Fi ou Bluetooth LE, avec des tests sur un adaptateur simulé. L'effacement (mode 04) demande une double confirmation, n'est jamais rejoué et n'est tracé comme « non confirmé » que si la commande a réellement été envoyée.
- **Historique des codes** : chaque lecture est enregistrée dans le coffre (schéma 2, migration automatique), avec saisie manuelle et import CSV. Base OBDex (CC0) embarquée pour décrire les codes.
- **Adaptateurs** : adaptateurs ELM327 de toutes marques ; **Ediag P02** (clone ELM327 v1.5, Bluetooth classique) attendu compatible (non testé sur le matériel), avec guide d'appairage. L'Ediag Elite n'est pas pris en charge directement : passer par l'import CSV.
- **Assistant IA local optionnel** (modèle khazarai Qwen3.5-4B Car Diagnostics, téléchargé à la demande, vérifié par SHA-256, moteur llama.cpp épinglé, exécuté sur 127.0.0.1 uniquement). Rien n'est envoyé en ligne.
- **Mise à jour automatique** signée. Cette version est la dernière à installer manuellement ; les suivantes s'installeront automatiquement.

### Corrigé
- L'empreinte du moteur de l'assistant est épinglée dans le code : réécrire `installed.ok` ne suffit plus.
- Annulation de l'assistant par requête : une ancienne fenêtre ne coupe plus une nouvelle question.
- Publication : le contrôle de version du canal de mise à jour n'est ignoré que si le canal n'existe pas encore.

### English

#### Added
- **OBD diagnostics (ELM327)**: read trouble codes, the warning lamp, freeze frame and VIN over serial (USB, classic Bluetooth), Wi-Fi or Bluetooth LE, tested against a simulated adapter. Clearing (mode 04) needs a double confirmation, is never replayed, and is logged as "not confirmed" only if the command was really sent.
- **Code history**: each reading is stored in the vault (schema 2, automatic migration), with manual entry and CSV import. Embedded OBDex (CC0) database describes the codes.
- **Adapters**: ELM327 adapters of all brands; **Ediag P02** (ELM327 v1.5 clone, classic Bluetooth) expected to work (untested on hardware), with a pairing guide. The Ediag Elite is not directly supported: use CSV import.
- **Optional local AI assistant** (khazarai Qwen3.5-4B Car Diagnostics model, downloaded on demand, SHA-256 verified, pinned llama.cpp engine, bound to 127.0.0.1 only). Nothing is sent online.
- Signed **automatic update**. This is the last version to install manually; later ones install automatically.

#### Fixed
- The assistant engine fingerprint is pinned in the code: rewriting `installed.ok` is no longer enough.
- Per-request assistant cancellation: an old window can no longer cut a newer question.
- Publishing: the update channel version check is skipped only when the channel does not exist yet.
