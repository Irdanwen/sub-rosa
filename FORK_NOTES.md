# FORK_NOTES — Sub Rosa (fork de June / os-june)

Ce fichier trace **chaque écart avec l'upstream** `open-software-network/os-june` (MIT) afin de garder
les synchronisations soutenables. Règle : **préférer l'ajout de fichiers** ; quand un fichier upstream doit
être modifié, garder le diff minimal, localisé, et le documenter ici.

- **Upstream** : `https://github.com/open-software-network/os-june.git` (remote `upstream`)
- **Fork base** : commit upstream `bce09361` (« Speed up macOS desktop release builds (#561) »)
- **Origin** : `git@github.com:Irdanwen/sub-rosa.git` (privé)
- **Releases/updater** : `Irdanwen/sub-rosa-releases` (public)

---

## Assistants privés (2026-09-21)

- `src-tauri/src/assistants/` possède les définitions portables, les références
  extraites localement, les brouillons guidés, les instantanés de conversation et
  les propositions multimédias à validation explicite (ADR-0058).
- Le moteur `agent_lite` exécute les assistants personnalisés sur les deux
  plateformes, avec filtrage des outils à la déclaration et à l'exécution.
  Le chat général desktop et l'administration des profils restent Hermes.
- Les migrations 027-030 et les commandes des deux listes accompagnent ces
  surfaces. La synchronisation utilise les classes chiffrées existantes ; son
  enveloppe spécifique de conversation empêche un ancien client d'ignorer les
  permissions. Les propositions payantes restent locales.
- L'interface partagée vit dans `src/components/assistants/`, les blocs de
  génération dans `src/components/chat-blocks/`, avec une composition de lecture
  commune aux chats desktop et mobile. Préserver les tests de consentement,
  d'isolation et de reprise lors des reprises de correctifs upstream.
- `references/lifecycle.rs` conserve les fichiers appartenant aux références
  actuelles ou aux instantanés de conversation. Les exports sélectionnent ces
  fichiers explicitement ; restaurer un assistant utilise un upsert sans
  suppression du parent pour conserver les références locales plus récentes.
  `references/worker.rs` avance au-delà des fichiers distants manquants, avec
  des limites de scan et d'extraction par reprise. La migration 030 conserve
  les curseurs locaux d'extraction et de découverte des fichiers à synchroniser
  entre deux lancements iOS, sans les exporter ni les synchroniser.

## Assistants sur téléphone (2026-10-04, v1.85.0)

- Le téléphone n'affiche plus `AssistantsSurface` (le composant desktop, resté
  intact) : ses écrans vivent dans `src/components/mobile/screens/assistants/`
  (bibliothèque, chat, éditeur, créateur, références, historique, avatar) et
  sont des vues de la pile de l'onglet (`nav.ts`, rendues dans `MobileApp`).
  La destination de notification `assistant` pousse `assistant-chat`.
- La saisie est commune à l'onglet Chat (`ChatComposer`), comme les bulles,
  la frappe progressive, la copie et le journal d'activité (`ChatParts`).
  `assistant_chat_start/send/retry` acceptent des `attachments` optionnels.
- Dans `agent_lite::run_turn`, le modèle de l'instantané d'un assistant prime
  sur celui de l'appelant : un tour d'assistant qui porte une image passe sur
  un modèle texte qui lit les images (`assistants::runtime::vision_model_for`)
  quand celui de l'assistant ne le fait pas, à confidentialité égale, sinon
  l'image est refusée ; le catalogue vient de `recent_media_catalog` (5 min),
  pas de trois lectures réseau par tour. `assistant_chat_start/send/retry`
  transmettent leur `TurnClaim` au tour lancé (`agent_lite::run_claimed`).
- `references/worker.rs` reboucle une fois depuis le début quand son point de
  reprise ne laisse plus de ligne devant lui : une référence ajoutée dont l'id
  trie en dessous (un avatar) est traitée par le balayage que sa commande a
  demandé, au lieu d'attendre une remise à zéro.
- L'avatar d'assistant (CONTEXT.md) : monogramme dérivé de l'id, ou une
  référence image. Aucune colonne nouvelle : `account::sync::apply` refuse
  les colonnes inconnues, un appareil pas à jour rejetterait l'assistant.
- Les brouillons de l'éditeur et du créateur sont dans `localStorage`
  (`src/lib/assistant-draft.ts`) et ne sont jamais synchronisés ; un brouillon
  écrit avant un enregistrement plus récent est reproposé, rebasé, avec un
  avertissement (jamais supprimé sans le dire).

## Correctif de configuration Hermes Windows (2026-09-21, v1.70.2)

`render_context_mcp_entry` dans `src-tauri/src/hermes_bridge.rs` échappe
l'argument complet `--proxy=...` avec `yaml_string()`. Interpoler le chemin
Windows brut dans une chaîne YAML entre guillemets doubles rendait toute la
configuration illisible, y compris le fournisseur d'inférence. Préserver cet
échappement lors des reprises upstream, ainsi que le test de relecture YAML
des chemins Windows locaux et UNC, avec et sans mémoire. `serde_yaml` est une
dépendance de test uniquement.

## Architecture du fork (résumé)

June parle à un backend `june-api` (crate `june`) qui détient les clés fournisseur et parle aux modèles.
Le fork **n'écrit rien** de cette logique : il **embarque `june-api` comme sidecar** et le pilote via les
Réglages. Carpe Diem = simple remplacement de `base_URL` (endpoint OpenAI-compatible, mêmes IDs de modèles
que Venice).

**Seam runtime (le cœur)** — June lit déjà l'URL et le bearer du backend à l'exécution via variables d'env :
- `src-tauri/src/june_api.rs::june_api_url()` lit `JUNE_API_URL` (runtime, non caché).
- `src-tauri/src/os_accounts.rs::access_token()` → en mode local, renvoie `OS_JUNE_LOCAL_DEV_BEARER_TOKEN`
  (gaté par `OS_JUNE_LOCAL_DEV`, user id `OS_JUNE_LOCAL_DEV_USER_ID`). Non caché.
- `load_local_env()` (dotenvy) charge un `.env` **une seule fois** et **n'écrase pas** l'env déjà défini.
  → Un `std::env::set_var(...)` fait dans le hook `.setup()` de Tauri est respecté par tous les appels suivants.

Le module fork `src-tauri/src/carpe_diem/` :
1. lit les réglages (base_URL en JSON non-secret, clé `cdm_` dans le **trousseau OS** via crate `keyring`) ;
2. choisit un **port TCP libre** + génère un **bearer aléatoire** ;
3. `set_var` en-process (`JUNE_API_URL`, `OS_JUNE_LOCAL_DEV=1`, `OS_JUNE_LOCAL_DEV_BEARER_TOKEN`, `OS_JUNE_LOCAL_DEV_USER_ID`) ;
4. **spawn `june-api`** avec l'env enfant (`JUNE__SERVER__PORT`, `JUNE__LOCAL_DEV__*`, `JUNE__UPSTREAMS__VENICE__BASE_URL/API_KEY`) ;
5. **health check** `/livez` avant de déclarer prêt ; redémarre au changement de clé/URL ; tue proprement au quit.

### Démarrage de `june-api` (mécanisme upstream, lu en P0)
- Dev upstream : `tauri.conf.json` → `beforeDevCommand` → `scripts/tauri-before-dev.mjs` spawn
  `cargo run -p june -- serve` (port `JUNE_API_PORT`/8080) **et** Vite (port `VITE_PORT`/1421). Réutilise le port si déjà ouvert.
- Le fork bascule ce dev pour que **l'app Rust** spawn le sidecar (dev = comme prod), `beforeDevCommand` ne lançant plus que Vite.
- Config `june-api` : Figment = `AppConfig::default()` → `config.toml` (dans le CWD) → env `JUNE__…` (séparateur `__`).
  Server bind `JUNE__SERVER__HOST:JUNE__SERVER__PORT` (défaut `127.0.0.1:8080` via config.toml `0.0.0.0:8080`).
- Endpoints **publics** (sans auth) : `/livez`, `/readyz`, `/healthz`, `/verify`, `/v1/models`. Les autres exigent `Authorization: Bearer <token>`.
- Auth local dev : `JUNE__LOCAL_DEV__ENABLED=true` → le bearer doit **matcher exactement** `JUNE__LOCAL_DEV__BEARER_TOKEN` ; `user_id` doit commencer par `usr_`.
- Le catalogue live `/models` de l'upstream est fetché au boot et mergé avec `config.toml` ; échec = **dégradation gracieuse** (warning, pas de crash), on garde les modèles de `config.toml`.

---

## Validation P0 (2026-07-01) — Carpe Diem

Clé `cdm_` de test fournie par l'utilisateur (jamais commitée ; utilisée en env local uniquement).

- ✅ **Transcription directe** Carpe Diem `POST /audio/transcriptions` (multipart, `nvidia/parakeet-tdt-0.6b-v3`)
  sur un WAV réel (macOS `say`) → **HTTP 200**, transcript renvoyé. *Le risque #1 du brief (multipart) est levé.*
- ✅ **Génération directe** Carpe Diem `POST /chat/completions` (`zai-org-glm-5-2`) → **HTTP 200**, résumé correct, usage compté (crédits OK).
- ✅ **`june-api` en mode local contre Carpe Diem** : boot OK, `/livez` `/readyz` `/healthz` = 200, écoute sur le port dynamique.
- ✅ **Tous les IDs de modèles par défaut de June existent chez Carpe Diem** (catalogue de 283 modèles) :
  `nvidia/parakeet-tdt-0.6b-v3`, `zai-org-glm-5-2`, `nvidia-nemotron-3-nano-30b-a3b`, `kimi-k2-6`, `zai-org-glm-5-1`, `zai-org-glm-5`.
- ✅ **Catalogue complet au boot** (résolu 2026-07-04, ex-limitation connue) : le parseur de
  `june-api/crates/providers/src/venice.rs` retombe sur le schéma OpenAI de Carpe Diem
  (`{object:"list",data:[{id,carpe_diem_type,…}]}`) quand le schéma Venice ne parse pas, et joint le pricing
  opérateur → ~94 modèles (89 text + 5 asr) dans le sélecteur. Détail dans « Découvertes » plus bas.

---

## Fichiers upstream modifiés

| Fichier(s) | Raison | Re-merge |
|---|---|---|
| `src-tauri/tauri.conf.json` | `productName`/`identifier`/titres fenêtres, scheme deep-link `osjune`→`subrosa`, `beforeDevCommand`→`pnpm run dev` (l'app spawn le sidecar). `externalBin`+updater ajoutés en P5/P7. | Garder les valeurs fork ; reprendre les champs upstream nouveaux |
| `src-tauri/tauri.macos.conf.json` / `.windows.conf.json` | `bundleName`/`publisher` rebrandés | Trivial |
| `src-tauri/build.rs` | Helper Swift : `CFBundleIdentifier`/`DisplayName`/`Name` + usage descriptions rebrandés (`co.opensoftware.june.*`→`xyz.carpediem.subrosa.*`) | Garder les IDs fork |
| `src-tauri/native/mac-dictation-helper/main.swift` | `ignoredBundleIdentifiers` aligné sur le nouveau bundle id du helper | 1 ligne |
| `src-tauri/Info.plist`, `index.html` | Chaînes visibles « June »→« Sub Rosa » | Trivial |
| `src-tauri/src/os_accounts.rs` | **Vidé** (1556 → ~170 lignes) : PKCE, store keychain de tokens, refresh, snapshot, `setup_deep_link` et les 7 commandes supprimés. Ne reste qu'un shim de session locale — `access_token`/`refresh_access_token` (bearer du sidecar), `cached_signed_in` (« le backend répond »), `load_local_env`, `open_in_browser`. Chemin et noms publics **gardés exprès** pour que les 7 fichiers appelants ne bougent pas (ADR 0017) | Conflit de contenu, pas d'add/delete. Tout apport upstream sur OAuth/keychain/billing est à **jeter**, pas à porter |
| `src-tauri/src/lib.rs` | `pub mod carpe_diem;` + `settings::setup`/`sidecar::setup` dans `.setup()` + commandes IPC dans `invoke_handler` + `sidecar::shutdown` dans `RunEvent::Exit` | Réappliquer les 4 hooks |
| `src-tauri/icons/*`, `src-tauri/gen/apple/Assets.xcassets/AppIcon.appiconset/*` | Icônes définitives Sub Rosa (rose sur fond prune, source `AppIcon.icns` 1024px sur le ProtonDrive `Projets Crypto/Sub-Rosa/`). ⚠️ `tauri icon` écrit les icônes iOS **directement dans l'appiconset de `gen/apple`** (jamais dans `icons/ios/`, qui n'est qu'une copie de courtoisie) ; ensuite retirer le canal alpha de tous les PNG iOS (App Store le refuse), p.ex. via un round-trip CoreGraphics `noneSkipLast`. ⚠️ Ne pas oublier les **icônes de dock thémées** `icons/themed/icon-<accent>.png` (embarquées dans le binaire par `theme_icon.rs` et appliquées au lancement via `set_dock_icon` — si elles restent sur l'ancien visuel, le dock affiche l'ancienne icône quelques instants après le launch, cf. v1.5.0-v1.6.2) : les régénérer avec `icons/themed/_src/generate.py` (rose recolorée par accent depuis `icon.icns` ; l'accent par défaut « rose » reste identique à l'icône du bundle) | Regénérer via `tauri icon`, resynchroniser `icons/ios/` depuis l'appiconset, aplatir l'alpha des PNG iOS, puis relancer `icons/themed/_src/generate.py` |
| `src/components/brand/roseMark.ts` (nouveau), `src/components/brand/JuneWordmark.tsx`, `src/components/account/AccountGate.tsx`, `src/styles/{hud,agent-hud,meeting-hud}.css`, `src/styles/app.css`, `src/assets/june-mark.svg`, `src-tauri/icons/tray-icon-template.png` | **Glyphe rose partout dans l'UI** : le zigzag June est remplacé par la rose Sub Rosa (path unique `ROSE_MARK_PATH`, viewBox `0 0 24 24` plein cadre, tracé potrace depuis `icon.icns`). Consommateurs : wordmark sidebar (`JuneWordmark`), `JuneMark`/`JuneGradientMark` (gates, onboarding, popover d'update, referral, hero chat mobile — noms de composants gardés), `--mark` en data-URI dans les 3 CSS de HUD (tailles de masque passées carrées), `.welcome-mark-symbol` 30×35→32×32, icône de menu bar (template alpha 44×44, testée par `menu_bar::tests`). Supprimés car morts : `public/os-june-{light,dark}.svg`, `src-tauri/icons/june-app-icon.svg` | Réappliquer le swap de glyphe ; garder le path des CSS HUD et de `roseMark.ts` en sync |
| `src/app/App.tsx` | Gate Carpe Diem (état + effet + `carpeDiemRequired` dans `appBlocked` + rendu du gate avant l'onboarding). Les gates compte (`signInRequired`, `fundingRequired`, `devAccountsUnconfigured`, `handleAccountChanged`, `handleSignOut`) sont **supprimés** ; le probe sidecar est borné (8 s) et rend `StartupFailure` en cas d'échec — c'est le garde anti-fenêtre-blanche upstream #853, déplacé du lookup compte vers le sidecar | Réappliquer le bloc gate ; **ne pas** réintroduire les gates compte |
| `src/components/settings/AppSettings.tsx` | Onglet « Carpe Diem » (union `SettingsTab` + `SETTINGS_TABS` + rendu de `<CarpeDiemSettings/>`) ; Models › More options : `VeniceApiKeyRow` (BYOK Venice) remplacée par `CarpeDiemKeyRow` (lien vers l'onglet Carpe Diem + purge d'une clé Venice legacy, qui écraserait la clé `cdm_` par requête) | 3 points + 1 rangée |
| `src/components/sidebar/Sidebar.tsx` | Entrée « Carpe Diem » ajoutée au groupe Personal de `SETTINGS_SIDEBAR_GROUPS` (sinon l'onglet est inatteignable) ; footer `SidebarIdentity` : une fois le solde chargé (`useCarpeDiemCredits`), le libellé « You » est remplacé par « N credits · ×0.42 » (solde disponible + facteur de prix du jour) avec icône carte | 1 item + bloc footer |
| `src/lib/tauri.ts` | Wrappers IPC `carpeDiem*` + types (ajout en fin de section provider) ; valeur `JUNE_COMMUNITY_URL`→`https://t.me/CarpeDiemCommu` (miroir d'affichage de la constante dans `commands.rs`, qui ouvre réellement le lien). Bloc `osAccounts*` + types `Account*`/`ReferralSummary` **supprimés** | Additif ; jeter tout apport upstream sur `osAccounts*` |
| `src-tauri/src/hermes_bridge.rs` + `src-tauri/src/hermes/june_web_mcp.py` | **Bugfix (candidat upstream, 2026-07-04)** : le MCP `june_web` relit les coordonnées du proxy (port éphémère + token) depuis `hermes-mcp/june_web_proxy.json` **à chaque appel d'outil**, au lieu d'argv/env figés au spawn. Sans ça, la gateway Hermes (launchd, survit à l'app) garde le port d'un ancien lancement après relance de l'app → toutes les routines cron échouent en `web_search`/`web_fetch` avec `[Errno 61] Connection refused`. Le script garde un mode legacy (argv = URL http, token en env) pour les process spawnés depuis une vieille config. | Proposer upstream ; sinon réappliquer fichier-coordonnées + entrée YAML `june_web` |
| `src-tauri/src/hermes_bridge.rs`, `scripts/bundle-hermes-runtime-windows.ps1`, `.github/workflows/{release,desktop}.yml` (Windows runtime, 2026-07-04) | **Fix runtime Hermes Windows** : (1) bug PowerShell dans le bundling CI — la restauration d'une env var absente écrivait `""` au lieu de la supprimer (coercion `$null`→`""` de PowerShell), tous les appels `uv` suivants échouaient (`UV_PYTHON_INSTALL_BIN … expected a boolish value`), et `continue-on-error` avalait l'échec → le NSIS v1.0.3 est sorti **sans** runtime embarqué ; (2) bundling Windows désormais bloquant dans `release.yml` + vérification explicite des fichiers du bundle ; (3) `WINDOWS_MANAGED_HERMES_INSTALL_SCRIPT` réécrit : bootstrap d'un `uv.exe` standalone épinglé (URL+SHA256 constantes dans `hermes_bridge.rs`, à garder en sync avec le .ps1) qui installe son propre CPython 3.11 — plus aucun besoin d'un Python système chez l'utilisateur ; (4) copy d'erreur visible neutralisée (« built-in agent runtime », plus de « June »/« Hermes ») ; (5) `desktop.yml` (job windows-rust) parse la syntaxe de tous les `.ps1` **et** du script embarqué | Réappliquer les 5 blocs ; garder l'URL/SHA uv en sync entre `hermes_bridge.rs` et le .ps1 |
| `scripts/patch-hermes-cron-shadow.sh` (nouveau), `scripts/bundle-hermes-runtime.sh`, `scripts/bundle-hermes-runtime-windows.ps1`, `src-tauri/src/hermes_bridge.rs` (MANAGED + WINDOWS_MANAGED install scripts) (**Fix 500 Routines**, 2026-07-06) | **Fix collision `sys.path` du plugin `cron`** : `plugins/platforms/{raft,discord}/adapter.py` font `sys.path.insert(0, parents[2])` — pour un adaptateur à `plugins/platforms/<name>/adapter.py`, `parents[2]` = `hermes-agent/plugins`. Inséré en tête de `sys.path`, ça fait résoudre le nom top-level `cron` vers le plugin `plugins/cron/` (provider de scheduler, sans sous-module `jobs`) au lieu du core `cron/`. Tout endpoint cron du dashboard fait alors `from cron import jobs` → `ImportError: cannot import name 'jobs' from 'cron'` → **HTTP 500** → bannière « Hermes API returned 500 » sur la page Routines. Intermittent : ne mord qu'une fois qu'un adaptateur de plateforme se charge et que son insert gagne le slot `sys.path[0]` après celui de `web_server` (PROJECT_ROOT). Reproduit et corrigé end-to-end (500→200) le 2026-07-06. **Fix** : pointer les deux inserts vers `parents[3]` (racine hermes-agent), comme le font déjà les `gateway/platforms/*.py` (un niveau moins profonds, donc leur `parents[2]` est déjà la racine — **ne pas y toucher**). Patch scopé aux 2 fichiers, idempotent, appliqué dans les 4 chemins qui déposent la source hermes-agent (2 bundles + 2 installeurs managés). | Réappliquer le patch dans les 4 chemins ; si upstream corrige (ou renomme le plugin `cron`), le patch devient no-op / à retirer |
| `src-tauri/tauri.conf.json` (fenêtre `main`, durcissement WebView2, 2026-07-08) | **`additionalBrowserArgs` : désactivation préventive de Local Network Access dans le webview.** Historique honnête : ajouté comme fix supposé du bug « Could not connect to Hermes gateway » sur un PC d'entreprise (stratégie Edge `LocalNetworkAccessAllowedForUrls` repérée dans `edge://policy`) — **ce n'était pas la cause** : le diagnostic sur machine (dump registre) a montré que WebView2 n'applique pas les stratégies du navigateur Edge (arbres `Policies\Microsoft\Edge\WebView2` vides) et le flag actif n'a pas résolu le bug. La vraie cause était le garde Origin du serveur Hermes (voir la ligne « Fix WS origin_mismatch » ci-dessous). L'arg est **conservé** en défense : Chromium déploie Local Network Access par défaut (M138+), et le jour où WebView2 l'active, le `ws://127.0.0.1` du chat serait bloqué. Conserve les défauts Tauri (`msWebOOUI,msPdfOOUI,msSmartScreenProtection`) qu'un `additionalBrowserArgs` explicite écraserait sinon. No-op hors Windows. | Garder l'arg ; si Tauri change ses défauts, re-fusionner la liste `msWebOOUI,…` |
| `scripts/patch-hermes-ws-origin.sh` (nouveau), `scripts/bundle-hermes-runtime.sh`, `scripts/bundle-hermes-runtime-windows.ps1`, `src-tauri/src/hermes_bridge.rs` (MANAGED + WINDOWS_MANAGED install scripts) (**Fix WS `origin_mismatch` Windows**, 2026-07-09) | **Le chat Windows ne s'est jamais connecté : garde Origin du dashboard Hermes.** `hermes_cli/web_server.py` protège `/api/ws` (et `/api/pty`) contre le DNS-rebinding : si le handshake WS porte un header `Origin` en `http(s)`, son hôte doit appartenir à `_LOOPBACK_HOST_VALUES = {localhost, 127.0.0.1, ::1}` (`_ws_host_origin_reason`), sinon `ws.close(4403)` **avant** accept → échec de handshake → bannière « Could not connect to Hermes gateway ». Or le webview Tauri v2 Windows sert l'app depuis **`http://tauri.localhost`** → `origin_mismatch` systématique. macOS passe car WKWebView est sur `tauri://localhost`, schéma non-web que le garde exempte explicitement ; tout le HTTP passe par le proxy Rust, donc **seul** le WS cassait (modèle/crédits OK, chat KO). Diagnostiqué sur machine utilisateur (backend HTTP 200 au moment de l'erreur + flag LNA actif = causes réseau éliminées), confirmé en lisant la source épinglée. **Fix** : ajouter `"tauri.localhost"` à `_LOOPBACK_HOST_VALUES` (ligne 331, unique avec son indentation ; un jumeau **non indenté** existe dans `_local_dashboard_request` et ne doit pas être touché). `*.localhost` = loopback par RFC 6761 (imposé par Chromium), donc zéro surface de rebinding ajoutée — le cas `evil.test` reste rejeté (vérifié contre la logique du garde épinglé). Patch idempotent appliqué dans les 4 chemins qui déposent la source hermes-agent (2 bundles + 2 installeurs managés), comme le fix cron-shadow. ⚠️ même limite que cron-shadow : un runtime **managé** déjà installé au même commit épinglé n'est pas re-patché (l'installeur ne re-tourne pas) ; les runtimes **bundlés** (NSIS/DMG) le sont à chaque build. | Réappliquer dans les 4 chemins ; si upstream ajoute `tauri.localhost` (candidat upstream) le patch devient no-op ; si upstream reformate la ligne 331, ré-ancrer les 3 motifs (`bad`/`good` du .sh, sed du script unix, `.Replace` des 2 .ps1) |
| `scripts/patch-hermes-service-label.sh` (nouveau), `scripts/bundle-hermes-runtime.sh`, `scripts/bundle-hermes-runtime-windows.ps1`, `src-tauri/src/hermes_bridge/managed_install.{sh,ps1}` (sortis de `hermes_bridge.rs` par `include_str!`), `src-tauri/src/hermes_bridge/gateway_label.rs` (nouveau), `gateway_start.rs` (**Un service gateway par home Hermes**, 2026-10-11) | **Toutes les builds Sub Rosa et un Hermes autonome partageaient `ai.hermes.gateway` / `Hermes_Gateway`.** `_profile_suffix()` (`hermes_cli/gateway.py`) renvoie `""` quand `HERMES_HOME == get_default_hermes_root()`, et cette dernière renvoie `HERMES_HOME` lui-même pour tout home hors `~/.hermes` (cas Docker) : chaque home « custom » se croyait racine par défaut. Le dernier `gateway start`/`install` réécrivait le service pour son home ; les autres perdaient leurs routines (debug contre release, release contre `~/.hermes`). **Fix** : `if home == default and home == _get_platform_default_hermes_home().resolve():` dans `_profile_suffix` seulement (`_profile_arg` a la même ligne et la garde) ; un home custom tombe sur le hash de chemin déjà prévu par Hermes. Hash de `HERMES_HOME` plutôt qu'un nom passé en variable : le plist launchd ne transmet que `PATH`, `VIRTUAL_ENV`, `HERMES_HOME`. Autres lecteurs du suffixe : s6 (conteneurs) et la garde multiplexeur (inerte, `multiplex_profiles` jamais activé). **Migration** : avant `gateway start`, si le runtime porte le marqueur, l'app retire le service au nom nu **seulement s'il nomme son propre home** (plist : `HERMES_HOME` ; Windows : lanceur sous `<home>\gateway-service\`, tâche exportée via `Export-ScheduledTask` en UTF-8). Le runtime managé note `"patches"` dans `runtime.json` (`HERMES_MANAGED_PATCHES`) : un runtime installé avant un nouveau patch est réinstallé — ce qui lève aussi la limite ⚠️ notée pour cron-shadow et ws-origin. | Réappliquer dans les 4 chemins ; si upstream change `_profile_suffix`, les 4 copies échouent bruyamment (testé) ; à chaque patch ajouté, étendre `HERMES_MANAGED_PATCHES`. |
| `src-tauri/windows/installer-hooks.nsh` (nouveau) + `src-tauri/tauri.windows.conf.json` (**Fix update Windows bloquée par le gateway**, 2026-07-10) | **Les mises à jour Windows exigeaient de tuer les processus à la main.** Le gateway Hermes (daemon des Routines) est conçu pour **survivre à l'app** (lancé depuis le dossier Démarrage) ; son `python.exe` tourne **depuis le dossier d'installation** et verrouille les fichiers que le NSIS doit remplacer. Le template NSIS de Tauri ne ferme que l'exécutable principal → update bloquée (dialogues retry/abort) ou runtime à moitié remplacé, kills manuels obligatoires. **Fix** : hooks `NSIS_HOOK_PREINSTALL`/`PREUNINSTALL` (`installerHooks` dans `tauri.windows.conf.json`) qui stoppent tout processus dont l'exécutable est sous `$INSTDIR` (scope par chemin : ne peut jamais toucher un python/app tiers). Le gateway repart tout seul (`start_hermes_gateway_if_needed` au lancement + entrée Démarrage au login). Attention au quoting NSIS : chaîne backtick, `$$_` pour le `$_` PowerShell. | Garder le hook ; si Tauri ferme un jour les processus enfants nativement, il devient redondant (pas nuisible) |
| `src-tauri/tauri.conf.json` + `src-tauri/src/hermes_bridge.rs` (skills bundlés, 2026-07-05 ; +remotion 2026-07-10) | **Pack de skills par défaut** : les 15 dossiers `.agents/skills/carpe-diem-*` du repo + `.agents/skills/remotion-best-practices` (skill officiel `remotion-dev/skills`, suivi dans `skills-lock.json`) sont bundlés en resources (`resources/skills/`) et `external_skill_dirs(app)` (ex-`external_skill_dirs()`) ajoute `resource_dir/skills` **après** les `~/.agents/skills` utilisateur (une copie utilisateur shadow le skill livré ; helpers `bundled_skill_dir`/`merge_external_skill_dirs`, précédence testée). Read-only dans l'éditeur de skills comme tout external dir. `tauri.ios.conf.json` garde `resources: null` → rien ne part sur iOS (pas de Hermes mobile). | Réappliquer les 17 entrées resources + le trio de fns ; re-lister les dossiers si le pack skills change |
| `src-tauri/src/hermes_bridge.rs` + `src-tauri/src/hermes/june_media_mcp.py` (nouveau) (MCP média agent, 2026-07-05) | **Outils média de l'agent** : MCP `june_media` (`generate_image`, `generate_video`, `generate_music`, `check_media`, `list_media_models`) sur le patron `june_web` (script + fichier de coordonnées partagé, relu à chaque appel). Le provider proxy loopback gagne 3 routes : `POST /v1/media/request` (délègue au proxy allowlisté du Studio `carpe_diem::media::carpe_diem_media_request` — la clé reste dans le process Rust), `POST /v1/media/save` (télécharge/décode dans la galerie `studio-media/` via les commandes artifact, retourne le path) et `GET /v1/media/catalog` (relaye le catalogue fusionné du Studio — traits/tier/prix/contraintes par modèle — pour que l'agent choisisse le modèle adapté à chaque demande ; défaut = trait Venice `default`, jamais l'ordre alphabétique). `AppHandle` threadé dans le proxy (`ensure_provider_proxy(app, bridge)`). Note `JUNE_SOUL_MEDIA_MD` ajoutée aux deux souls (sans le mot « sandbox », gardé par `unsandboxed_soul_makes_no_sandbox_claims`). Motivation : le jail Seatbelt bloque le keychain, donc le CLI du skill carpe-diem-media ne peut pas résoudre de clé en session sandboxée. | Réappliquer script + consts + 2 routes + threading AppHandle + entrée YAML + soul note |
| `june-api/crates/providers/src/venice.rs` | **Fallback catalogue Carpe Diem** : `priced_models` tente le shape Venice puis le shape OpenAI-flat (`carpe_diem_type`) + join `GET {racine}/pricing` (structs `CarpeDiem*`, `carpe_diem_priced_model_items`). Sans lui, retour aux 6 modèles curatés de `config.toml`. | Conflits probables sur `priced_models`/`fetch_models` ; réappliquer le bloc fallback (les fns/structs `carpe_diem_*` sont additives) |
| `june-api/crates/config/src/lib.rs` (`UpstreamConfig::operator_root`/`catalog_base_url`), `june-api/crates/providers/src/{venice,venice_image,venice_augment}.rs` (constructeurs catalogue/image/augment), `src-tauri/src/carpe_diem/{branding,settings,media}.rs`, `src/lib/branding.ts` (**split rail `/router` vs `/v1`**, 2026-07-22) | **Adoption du rail best-price `/router` de Carpe Diem.** CD a ajouté `…/api/operator/router` (agrégateur qui price chat/embeddings/audio sur Carpe + marchés externes, sert le moins cher, retombe sur Carpe — **peut sortir les prompts du TEE**) **en plus** de `…/api/operator/v1`. Le `/router` ne miroir QUE les chemins OpenAI-standard (chat, embeddings, audio) ; **images (reshapées OpenAI), vidéo, `/augment/*`, `/models`, `/pricing`, `/credits`, `/prepaid/*` n'existent que sous `/v1`**. Décision produit : **défaut passe à `/router`** (nouveaux installs ; les installs ayant déjà stocké `/v1` le gardent — pas d'upgrade auto). Mécanique : la base stockée = **rail d'inférence** ; les endpoints hors-router **dérivent** le `/v1` via `operator_root()`/`catalog_base_url()` (strip `/router`→`/v1`). june-api : chat (`VeniceChat`) + transcribers restent sur `base_url` (donc `/router`) ; `VeniceModelCatalog`/`VeniceImageGenerator`/`VeniceAugment` passent à `config.catalog_base_url()`. Pas de nouveau champ de config (donc **zéro churn des littéraux `UpstreamConfig` de test** ; une base sans suffixe `server.uri()` reste inchangée). src-tauri : `settings::{operator_root,catalog_base_url,default_catalog_base_url}` ; `media.rs` (proxy + catalogue + `resolve_media_url`) et `settings.rs` (test/credits/billing) épinglés au catalogue. Embeddings mémoire restent sur le rail d'inférence (`recall.rs`, inchangé) — modèle épinglé par id, risque de vecteurs incohérents ~nul (fallback Carpe). **UI (2026-07-22)** : plus de champ libre de base URL ; `CarpeDiemSettings.tsx` (composant fork, desktop + mobile compact) expose un `SegmentedControl` **V1 / Router** avec message d'avantage/avertissement dynamique (Router = « peut sortir du réseau confidentiel »). Le DTO `CarpeDiemSettingsDto` porte `router_base_url`/`v1_base_url` (dérivés de `operator_root()`) ; le choix appelle `carpe_diem_set_base_url` avec l'URL correspondante (pas de nouvelle commande). | Réappliquer les 2 méthodes sur `UpstreamConfig` (additives) + les 3 constructeurs `catalog_base_url()` ; si upstream change `base_url`, garder le principe « base stockée = inférence, catalogue dérivé ». Si CD mirror un jour `/models`/images/etc. sous `/router`, ce split devient simplifiable |
| `june-api/crates/providers/src/{retry,venice,venice_image,venice_augment,openai}.rs`, `src-tauri/src/agent_lite/mod.rs`, `src-tauri/src/june_api.rs` (**402 amont → insufficient_credits**, 2026-07-14) | **Un 402 de Carpe Diem ne doit plus se déguiser en 502 `upstream_provider_failed`.** Upstream June collapse tout statut non-2xx amont en `DomainError::UpstreamProvider` — logique là-bas (la clé Venice est celle de June, un 402 = leur problème d'infra), fausse ici (la clé `cdm_` est celle de l'utilisateur : un 402 = son solde/rail prepaid). Helper `retry::error_for_status` (402 → `DomainError::InsufficientCredits`, sinon `UpstreamProvider`) appliqué aux 6 sites de collapse facturés (transcription Venice+OpenAI, chat note-gen, proxy agent chat, image, augment) → le sidecar répond `402 insufficient_credits` (4301), déjà rendu en bannière/notice crédits par le frontend (`isInsufficientCreditsMessage`). Mobile : agent-lite spécial-case le 402 (`agent_lite_credits`, « balance is too low » pour matcher le matcher). Desktop : libellé client `june_api.rs` re-wording fork (« Your Carpe Diem balance is too low. Top up your credits to continue. »). Contexte : incident CD du 2026-07-14 (rail prepaid refusant tout malgré solde OK) affiché comme une panne provider opaque. | Réappliquer le helper + le mapping aux 6 sites (attention : upstream considère un 402 comme SIEN — ne pas reprendre leur logique), le branch 402 d'agent-lite et le libellé de `june_api.rs` |
| `june-api/crates/{domain/src/lib.rs, services/src/error.rs, api/src/error.rs, api/src/envelope.rs, api/src/handlers/issues.rs, providers/src/retry.rs}`, `src-tauri/src/agent_lite/mod.rs`, `src/lib/{errors.ts, agent-chat-runtime.ts}`, `src/components/{agent/AgentWorkspace.tsx, note-editor/NoteFailureBanner.tsx}` (**429 amont → upstream_rate_limited**, 2026-07-17, [ADR-0012](docs/adr/0012-upstream-rate-limit-distinct-from-provider-failure.md)) | **Jumeau du 402 ci-dessus, pour le 429.** Un rate-limit amont (`429 UPSTREAM_RATE_LIMIT` / « rate limit reached ») ne doit plus se déguiser en `502 upstream_provider_failed` (le modèle est occupé, pas en panne). `retry::error_for_status` mappe `TOO_MANY_REQUESTS` → nouveau `DomainError::UpstreamRateLimited` (threadé domain→services→api : `ServiceError::UpstreamRateLimited`, `ApiError::UpstreamRateLimited` → `429` + `Retry-After: 5` + `error_code 4291` + message `upstream_rate_limited`, en miroir de `AuthorizationDenied`). Genuine 5xx/502 inchangé (test de forme préservé). Frontend : notice `upstream-busy` (`agent-chat-runtime.ts`, matcher large `isUpstreamRateLimitedMessage` sur les chemins live + sentinel strict `isUpstreamRateLimitedErrorSentinel` sur le persisted, garde JUN-169), composant `UpstreamBusyNoticePart` (`AgentWorkspace.tsx`), message notes (`NoteFailureBanner.tsx`), message mobile (`agent_lite` branch 429 + `is_rate_limit_detail`). Portée : **429 + 503** (`MODEL_INFRA_SATURATED` = le cas dominant d'un modèle chaud ; addendum ADR-0012 du 2026-07-17) ; 500/502/504 restent provider-failed. Matcher frontend + `is_rate_limit_detail` mobile captent aussi le vocabulaire de saturation brut (`saturated`, `no_provider`, `provider_capacity`). **Addendum reload (2026-07-17)** : un tour interrompu **sans erreur persistée** (502 abandonné après retries, crash, app fermée mid-turn) reste invisible au rechargement (Hermes n'écrit aucune ligne pour l'appel mort ; la live `error` frame est en mémoire seule). Détecté par la *forme* du dernier message persisté — `hermesMessagesEndInterrupted` (dernier message `tool`, ou assistant avec `tool_calls` non résolus) dans `agent-chat-runtime.ts` — et surfacé par `withInterruptedTurnNotice` → notice `interrupted` + `InterruptedNoticePart` (`AgentWorkspace.tsx`, réutilise `onRetry`). Gardé `!working && !waiting`, cède à toute notice live plus spécifique. Ne reclasse PAS le 502 (structurel, pas basé sur le texte d'erreur). | Réappliquer le variant aux 4 boundaries + `error_for_status` (429 ET 503), la notice + les 2 matchers frontend, le branch 429/503 d'agent-lite ; garder le split large/strict. Reload : réappliquer `hermesMessagesEndInterrupted` + `withInterruptedTurnNotice` + le kind `interrupted` + `InterruptedNoticePart` + le câblage dans le calcul de `hermesTurns` (garde `!working && !waiting && interrupted`) |
| `june-api/crates/providers/src/{retry,venice}.rs`, `src-tauri/src/agent_lite/mod.rs`, `src/lib/{errors.ts, agent-chat-runtime.ts}`, `src/components/agent/AgentWorkspace.tsx` (**retry backoff agent-chat + notice provider-failed**, 2026-07-20, [ADR-0012 addendum](docs/adr/0012-upstream-rate-limit-distinct-from-provider-failure.md)) | **Le chemin agent-chat était le seul chemin amont sans retry** (cleaner et transcribers ont `UPSTREAM_ATTEMPTS`) alors que la doc Carpe Diem classe 429/502/503 « transient, retry with exponential backoff ». `complete_raw` → boucle `AGENT_CHAT_ATTEMPTS = 3` / backoff exponentiel `AGENT_CHAT_BACKOFF` 1s→2s (constantes dans `retry.rs`), replay sur statuts retryables (408/429/5xx) + erreurs transport retryables ; un échec de lecture du body après un 200 n'est PAS rejoué (génération déjà facturée amont). Les deux shells en profitent (même seam sidecar). En plus : un échec qui survit aux retries se plie en notice `provider-failed` (matchers `isUpstreamProviderFailureMessage`/`…ErrorSentinel`, carte `ProviderFailedNoticePart` « The model provider could not answer this message… », branch mobile `agent_lite_provider_failed` via `is_provider_failure_detail`) au lieu du dump brut `upstream_provider_failed` — sans reclasser le 5xx (le wording ne dit jamais « busy », forme wire inchangée). | Réappliquer la boucle retry dans `complete_raw` (+ `complete_raw_once`, seuil clippy 4 args : le modèle se relit du body) et les constantes ; côté UI réappliquer le kind `provider-failed` aux 4 points de pliage (turnNotice, message.complete failed, persisted Hermes, messageToTurn) + la carte + le branch agent-lite |
| `june-api/crates/providers/src/venice.rs` (**normalisation du rail `/router` → contrat Venice/SSE**, 2026-07-22, [ADR-0015](docs/adr/0015-normalize-carpe-diem-router-responses.md)) | **Le rail `/router` cassait l'inférence de deux façons, même racine** (june-api suppose la sémantique `/v1` de Venice). (1) `/router` renvoie `message.content: null` pour les modèles *reasoning* (`kimi-k3`) → `usage_from_chat_body` bindait tout le `ChatCompletionResponse` typé (content `String` requis) juste pour lire l'usage → un 200 valide se pliait en `502 upstream_provider_failed`. (2) `/router` **ignore `stream: true`** et répond un `application/json` bufferisé → le client (Hermes/agent-lite) qui a demandé du SSE voit « empty stream with no finish_reason ». Fix dans `complete_raw_once` : **un 200 amont ne devient jamais une erreur client** — usage lu sur un `Value` lenient (`token_usage_from_value`, découplé de la forme du message ; illisible → warn + zéro, jamais 502) ; `ChatCompletionMessage.content` → `Option<String>` (corrige aussi la note-gen `complete_once`/`first_choice_text`) ; si `stream:true` **et** amont non-SSE → `synthesize_sse_stream` rebâtit les frames SSE façon `/v1` (chunk content/reasoning préservant `reasoning_content`, chunk finish, frame usage, `[DONE]`), garde content-type-driven donc `/v1` SSE et clients non-stream **passent inchangés** (+ forward-compat si `/router` streame un jour). Bufferisé (pas token-par-token) = pas de régression latence (june-api bufferise déjà). Les deux shells en profitent (`june-embed` iOS partage ce code). Validé en réel contre `/router` : `kimi-k3` non-stream 8/8 200 (était ~50% 502), `stream:true` 8/8 SSE valide. **Complément 2026-07-23 (addendum ADR-0015)** : la synthèse SSE omettait `message.tool_calls` → un turn tool-call sur `/router` arrivait comme delta vide (« No reply: empty content » côté Hermes, systématique avec `openai-gpt-56-terra` dont le reasoning est chiffré). `assistant_delta_from_message` (extrait de `synthesize_sse_stream`) forwarde désormais `tool_calls` en backfillant l'`index` par position. Validé en réel : stream+tools via le sidecar → chunk tool-call + `finish_reason:"tool_calls"` + usage + `[DONE]`. | Réappliquer les 3 changements dans `venice.rs` (struct `content` Optional + `usage_from_chat_body` Value-based + `synthesize_sse_stream`/`EVENT_STREAM_CONTENT_TYPE` + la branche de normalisation dans `complete_raw_once`) ; additif, conflits probables avec les autres blocs venice.rs (catalogue, error mapping, retry) mais zones distinctes |
| `june-api/crates/providers/src/venice.rs` + `crates/config/src/lib.rs` + `crates/providers/src/retry.rs` (**retenue de `stream_options` sur le rail `/router`**, 2026-07-29, [addendum ADR-0015](docs/adr/0015-normalize-carpe-diem-router-responses.md)) | **3e cause d'échec `/router`, en amont des deux précédentes : le tour n'était même pas accepté.** `complete_raw` injecte `stream_options: {include_usage: true}` dès que le client demande `stream: true` (pour la frame usage du métrage) ; `/router` **rejette ce champ en 400** dès que l'arbitrage part sur un marché externe (il retire `stream: true` du corps qu'il relaie mais garde `stream_options` → le validateur du marché refuse un corps qui était valide au départ). 400 = non rejouable (`is_retryable_status`) → `502 upstream_provider_failed`. Mesuré : `llama-3.3-70b` 0/10 sur `/router` vs 10/10 sur `/v1`, `zai-org-glm-5-2` 2/10, `claude-opus-5` 10/10 — tout échec porte `X-Carpe-Route-Market: none`, tout succès `carpe` ; d'où une intermittence qui suit le prix des marchés. Fix : `UpstreamConfig::is_router_rail()` (voisin de `catalog_base_url()`) amorce un flag `stream_options_supported` par `VeniceChat` à `false` sur une base `/router` (le rail ne streame jamais : 0/8 modèles, donc aucune frame usage à demander — l'usage se lit sur le corps bufferisé comme avant). **Retenir = retirer, pas seulement ne pas injecter** : Hermes met `stream_options` de lui-même sur chaque tour streamé (`chat_completion_helpers.py`) et le sidecar relaie le corps client, donc le champ est supprimé du corps sortant quel qu'en soit l'auteur ; **et** filet générique : sur **tout** 400, si le corps sortant porte encore `stream_options`, le champ est retiré et le tour rejoué une fois (ni tentative ni backoff consommés, borné par un flag local) — le flag process n'est éteint **que si ce rejeu réussit**. On ne parse **pas** le texte du rejet (1er design, écarté) : ces 400 échoient la requête, donc un match sur le nom du champ se déclencherait aussi sur un 400 sans rapport (modèle invalide, contexte dépassé) et coûterait sa frame usage à tous les tours suivants — silencieusement, et avec facturation réelle chez upstream June. `UpstreamAttemptError` gagne `stream_options_rejected` + un constructeur `new()` (les 6 littéraux des autres providers passent par lui). Validé en réel avec le corps exact de Hermes (`stream_options` envoyé par le client) : **36/36** via le sidecar réel, 2 rails × 3 modèles, frame usage présente, `/v1` inchangé. Défauts amont rapportés dans `docs/reports/2026-07-29-carpe-diem-router-rail.md`. | Additif : réappliquer `is_router_rail()` (config), le champ + `new()` (retry.rs), le flag + la branche de repli dans `complete_raw` et `rejects_stream_options()` (venice.rs). Si upstream touche à l'injection de `stream_options`, garder la garde du flag |
| `src-tauri/src/hermes_bridge.rs` (**`busy_input_mode: queue` dans le config.yaml rendu**, 2026-07-23) | **Hermes 0.19 a changé la politique busy du gateway** : un `prompt.submit` pendant un turn actif n'est plus rejeté 4009 « session busy » — sous le défaut `busy_input_mode: interrupt` il met le prompt en file ET tue le turn en cours, affiché « Operation interrupted: waiting for model response (Xs elapsed) » (vu sur Windows : message dupliqué → turn détruit, reproduit en live via 2 `prompt.submit` sur le gateway mac : ack `{status:"queued"}` + interruption). Le composer June est conçu autour du contrat 4009 non destructif (steer via `session.steer`, resend en follow-up). **Fix** : `render_hermes_config` épingle `display.busy_input_mode: queue` — un envoi en course attend la fin du turn au lieu de le détruire (test `render_hermes_config_pins_queue_busy_input_mode`). | Garder la ligne `busy_input_mode: queue` dans le bloc `display:` du template ; si upstream adapte son frontend à la sémantique 0.19, aligner |
| `src-tauri/src/hermes_bridge.rs`, `src/lib/agent-composer-slash-commands.ts`, `src/lib/hermes-control-plane/{methods.ts, compatibility/matrix.ts}`, `src/components/agent/AgentWorkspace.tsx` (**Autonomie des tâches longues : budgets de tour + soul note + `/goal`**, 2026-07-23) | **L'agent s'arrêtait sur les gros travaux et l'utilisateur devait re-prompter « continue » en boucle** (vu sur Windows : batch de 234 appels API relancé à la main toutes les few minutes). Trois causes/fix : (1) **Budgets** : le template config.yaml passe `agent.max_turns` 90→200 et le kill d'inactivité `gateway_timeout` 1800→7200 s (warning 900→3600 s) — invariant : `gateway_auto_continue_freshness` (3600→10800 s) doit rester **supérieur** au timeout, sinon un turn interrompu près de la limite est classé « stale » et ne se résume plus au message suivant (test `render_hermes_config_extends_long_run_budgets`). (2) **Soul** : note `JUNE_SOUL_LONG_TASKS_MD` (les deux variantes) — travail long ⇒ process en arrière-plan `background=true` + `notify_on_complete=true`/`watch_patterns`, puis fin de tour : le poller de notifications du tui_gateway **réveille l'agent tout seul** à la fin du process (`_notification_poller_loop` enchaîne `_run_prompt_submit` si la session est idle) ; sans cette note le modèle découpe en tours interactifs qui attendent l'utilisateur (test `june_soul_teaches_background_continuation_for_long_work`). (3) **`/goal` au composer** (boucle Ralph native Hermes : juge post-turn + continuation jusqu'à « done », budget `goals.max_turns` 20) : commande builtin (`parseSlashGoalArgument` : vide/status/pause/resume/clear + alias stop/done ; sinon texte du goal), dispatchée via le seam typé `dispatchGoalCommand` — **impérativement en params `name`/`arg`** : le `command.dispatch` du serveur épinglé ignore la forme `command` pour les pending-input commands (vérifié sur gateway vif ; la forme `command` de `switchActiveSessionModel` répond 4018). Trois chemins d'envoi : verbes de contrôle → dispatch seul + notice ; set pendant un turn **actif** → dispatch seul (le juge post-turn ramasse le goal à la fin du turn courant, rien n'est interrompu) ; set à froid → `submitHermesSession` avec le nouveau seam `beforePrompt` (armer le goal avant le prompt kickoff, échec = abort par le chemin de cleanup commun). Notice composer `goalNotice` scopée session (patron model-switch), première ligne du retour gateway. Tests : `hermes-goal-command`, `agent-composer-slash-commands`. | Réappliquer : le bloc `agent:` du template (garder l'invariant freshness > timeout), la soul note dans les **deux** formats, la commande `goal` (def+parse+notice) dans la lib slash, `dispatchGoalCommand` (name/arg !) dans methods.ts + rationale matrix, `runGoalSlashCommand`/`dispatchGoalToSession`/`beforePrompt`/`goalNotice` dans AgentWorkspace |
| `src/components/agent/AgentWorkspace.tsx` (**sélecteur de modèle résilient + surfaçage tour en échec**, 2026-07-17) | Deux fixes liés à l'instabilité amont. (1) `loadGenerationModel` : `Promise.allSettled` au lieu de `Promise.all` — un échec transitoire de `/v1/models` (sidecar au boot, amont qui flappe) ne doit plus vider `defaultGenerationModelId`/`generationModels` (sinon le chip de modèle disparaît sur le hero → l'utilisateur piégé sur un modèle mort sans pouvoir changer). Préserve le dernier catalogue connu + le réglage persité (local). (2) `refreshHermesSession` : préserve les frames `error` à travers le clear des live events (Hermes ne persiste jamais l'erreur d'un échec mid-tool-loop → le tour se réglait en silence) ; statut « failed »/« Sub Rosa hit a problem » au lieu de « finished » quand une frame error subsiste. | Réappliquer les deux blocs (additifs) dans le composant fork |
| `src/lib/agent-chat-runtime.ts`, `src/components/agent/AgentWorkspace.tsx` (**l'activité d'une session vient du runtime**, 2026-07-25, [ADR-0016](docs/adr/0016-session-activity-comes-from-the-runtime.md)) | **Le frontend déclarait un tour terminé au bout de ~2,5 s de boucle d'outils.** `sessionHasAssistantAfterLatestUser` (« un message assistant existe après le dernier message user ») était utilisé comme test de fin de tour, or une boucle d'agent persiste une ligne assistant à **chaque** étape (Hermes 0.19 scelle le commentaire mid-turn en `message.interim`, et chaque étape tool écrit une ligne assistant + une ligne `tool`). Conséquences signalées comme 4 bugs distincts : bouton Stop qui redevient Envoyer en plein run (donc follow-up soumis en nouveau tour au lieu d'être steeré), « Sub Rosa finished » annoncé en cours de route, notice `interrupted` d'ADR-0012 affichée sur un tour qui continuait, et poll éteint → chat qui paraît mort. **Fix** : seul un événement gateway terminal ou `session.active_list` (déjà interrogé par le poll 2,5 s, 2 misses) termine un run — `reconcileWorkingSessionsAgainstRuntime` + le nouveau `settleSessionRun` (qui porte aussi le statut « failed » quand une frame `error` subsiste, cf. la ligne « surfaçage tour en échec » ci-dessus). Le transcript est rétrogradé en **fallback unidirectionnel**, utilisé seulement quand la gateway du mode ne répond pas, via `hermesMessagesShowCompletedTurn` (réponse assistant **et** aucun tool call pendant) ; il garde ses autres rôles (promotion du rapport d'incident, purge du buffer live) sur le test faible renommé `hermesMessagesHaveAssistantReply`. Filet : un `hermesBridgeStatus()` qui répond `running: false` règle les sessions restaurées par la continuité (le poll ne tourne pas sans bridge). Tests : 4 dans `agent-workspace.test.tsx` (loop vivante / loop morte + notice / fallback gateway injoignable × 2 formes), bloc « turn settlement » dans `agent-chat-runtime.test.ts`. | Réappliquer : les 2 helpers exportés dans `agent-chat-runtime.ts`, `settleSessionRun` + la branche fallback de `reconcileWorkingSessionsAgainstRuntime`, le retrait du settle dans l'effet de sélection **et** dans `refreshHermesSession` (garder la préservation des frames `error`), `hermesSessionMessagesRef`, le filet `!status.running`. Si upstream a bougé ces blocs, garder l'invariant : le transcript ne termine jamais un run tant que le runtime est joignable |
| `src/lib/hermes-control-plane/event-classifier.ts`, `src/components/agent/AgentWorkspace.tsx` (**l'abonnement live survit au tour**, 2026-07-25, [ADR-0016 addendum](docs/adr/0016-session-activity-comes-from-the-runtime.md)) | **Miroir du bloc précédent : l'app arrêtait aussi d'écouter trop tôt.** `attachHermesSessionEventListener` se détachait (`unlisten()`) sur la première frame terminale, et `background.complete`/`background.completed` étaient classés terminaux. Or depuis la note soul v1.27.0, le travail long **doit** passer par un process background : c'est le poller de notifications du gateway qui enchaîne un nouveau tour à la fin du process — donc la frame qui *annonçait* le réveil était celle qui tuait l'abonnement et réglait la session. Le tour enchaîné (idem `/goal`, idem routine cron) ne streamait alors chez personne, et comme le run était réglé le poll 2,5 s ne tournait plus non plus → conversation figée jusqu'à ce que l'utilisateur tape quelque chose (« le chat s'arrête, je dois le relancer »). **Fix** : (1) `background.*` retiré de `isTerminalHermesEvent` et classé `lifecycle` (pas `unsupported`, sinon notice « événement inconnu » sur une frame que June traite) ; (2) l'abonnement est scopé **session** et non tour — remplacé par le submit suivant (chaque attach retire le précédent : jamais de doublon), démonté à l'unmount / à la suppression de session ; (3) `recoverFromGatewayClose` couvre toutes les sessions dont on a un runtime id (pas seulement working/waiting) et **ré-attache** l'abonnement avec le runtime id que le resume vient de créer (le handler survivant filtre sur l'id capturé à l'attach). Tests : 3 dans `agent-workspace.test.tsx` (background non terminal / tour enchaîné streamé / reconnexion d'une session idle — les 2 premiers vérifiés rouges sans le fix) + 1 dans `hermes-control-plane-classifier.test.ts`. Le mock gateway des tests capture désormais `onClose`. | Réappliquer : la liste `isTerminalHermesEvent` sans `background.*`, le retrait de `unlisten()` dans la branche terminale (garder tout le reste du corps), `type.startsWith("background.")` dans `isLifecycleType`, et les 3 changements de `recoverFromGatewayClose`. Invariant à préserver : rien ne doit détacher l'abonnement à la fin d'un tour |
| `src/components/agent/AgentWorkspace.tsx`, `src/lib/{agent-events.ts, agent-notifications.ts}` (**résolution du runtime id avec éviction**, 2026-07-25, [ADR-0016 addendum](docs/adr/0016-session-activity-comes-from-the-runtime.md)) | **« session not found » définitif à la reprise d'une session.** Les RPC d'une session sont clés par le runtime session id (pas le stored id) ; 4 sites inlinaient `cached ?? session.resume` et **aucun n'évinçait le memo** quand il devenait mort (Hermes redémarré, process reapé, machine en veille). Le gateway répondait `Session not found`, l'id pourri restait en cache → tous les envois suivants de la conversation échouaient à l'identique jusqu'au redémarrage de l'app, avec le texte wire brut en bandeau **et** une notification desktop « Sub Rosa hit a problem » pour un message jamais parti. **Fix** : `resolveRuntimeSession(storedSessionId, gateway, {forceRefresh, acquireGateway})` unique (memo → resume → éviction), retourne aussi **la gateway qui a répondu** ; utilisé par `submitHermesSession`, `fetchSessionUsage`, `dispatchGoalToSession`, `recoverFromGatewayClose`. Le chemin d'envoi rejoue le tour **une fois** sur un runtime frais quand `prompt.submit` répond session-gone (via `runTurnOn` : ré-attache le listener, rejoue `beforePrompt` et ré-attache les images — cet état vivait dans le process mort). Échec terminal → `SESSION_RUNTIME_GONE_MESSAGE` (jamais le texte wire) + `silent: true` sur le statut (nouveau champ de `AgentSessionStatusDetail`, honoré par `notifyAgentSessionStatus`) : la notification desktop ne répète pas ce que le composer vient d'afficher. Repli inter-mode **unidirectionnel** : une session enregistrée Unrestricted est retentée sur le runtime sandboxé (l'inverse escaladerait silencieusement le write access — l'absence dans la map = sandboxé, cf. `agent-session-modes.ts`). Tests : 3 dans `agent-workspace.test.tsx` (replay réussi — vérifié rouge sans le fix —, échec au submit, échec au resume). | Réappliquer `resolveRuntimeSession` + `remember/forgetRuntimeSessionId` + `runTurnOn` et le repli session-gone du submit ; garder l'unidirectionnalité du repli de mode et le champ `silent` |
| `src/lib/hermes-background-processes.ts` (**nouveau**), `src/lib/hermes-control-plane/{events.ts, event-classifier.ts}`, `src/components/agent/AgentWorkspace.tsx`, `src/styles/app.css` (**visibilité des tâches de fond**, 2026-07-25, [ADR-0016 addendum](docs/adr/0016-session-activity-comes-from-the-runtime.md)) | **Depuis la note soul v1.27.0, un tour réglé ≠ une session inactive** : l'agent parque le travail long dans un process background et termine son tour, la gateway le réveille à la fin. L'app rendait les deux états à l'identique — tour terminé, composer inactif, rien nulle part pour dire qu'un job de deux heures tournait — donc l'utilisateur re-promptait pour savoir si quelque chose se passait (exactement ce que la note soul cherche à supprimer). **Fix** : nouveau store singleton `hermesBackgroundProcessStore` (patron des stores hermes-* existants : `record`/`forSession`/`clearFinished`/`clearSession`/`subscribe`/`getVersion`, cap 20 par session), alimenté depuis l'abonnement live ; `BackgroundWorkNotice` en dernier maillon de la chaîne de notices du composer — la seule qui reste affichée composer au repos, avec la commande et le temps écoulé (tick 15 s) ; à la fin du dernier process, « Background task finished. Sub Rosa is picking it back up. » jusqu'au `message.start` du tour enchaîné. La notice `interrupted` d'ADR-0012 lui cède (un tour qui a parqué un job attend, il n'est pas coupé — proposer un retry dupliquerait le travail). Deux points structurants : (1) `JuneHermesEvent.lifecycle` gagne `rawType` — `status` masque le type wire dès que la frame porte un champ status, donc un consommateur ne pouvait plus savoir de quel lifecycle il s'agissait ; (2) le store est clé par le **stored** session id passé par l'appelant, jamais par le `sessionId` de la frame (= runtime id), sinon tout est classé sous une clé que personne ne lit. Détection volontairement tolérante (plusieurs noms de champs pour handle/commande/flag background) : une forme inconnue = pas de bandeau, jamais un bandeau faux. Vérifié visuellement (4 états + viewport étroit) : le CSS a dû être corrigé, `max-width: min(…, 100%)` sur `.agent-composer-notice` + `flex: 0 1 auto` sur la commande, sinon une commande longue débordait au lieu de s'ellipser. Côté sidebar : `AgentSessionsChangedDetail.backgroundSessionIds` (optionnel, additif) → point creux sur la ligne de session (`data-status="background"`, entre working et unread), pour qu'une tâche parquée sur une AUTRE conversation reste visible. Tests : `hermes-background-processes.test.ts` (10) + 3 dans `agent-workspace.test.tsx` (bandeau, passage de relais, diffusion sidebar). | Réappliquer le store + la notice + le champ `rawType` du classifieur + `backgroundSessionIds` ; garder l'invariant « clé = stored session id » et la tolérance de détection |
| `src/lib/hermes-process-notice.ts` (**nouveau**), `src/lib/{agent-chat-runtime.ts, hermes-adapter.ts, agent-chat-gallery.ts}`, `src/components/agent/AgentWorkspace.tsx`, `src/styles/app.css` (**les notifications de process ne sont pas des messages de l'utilisateur**, 2026-08-01) | **L'app avait l'air d'envoyer des messages que l'utilisateur n'avait pas écrits.** Suite directe de la note soul v1.27.0 : quand un process de fond matche un `watch_patterns` ou se termine, la gateway réveille l'agent en **soumettant la notification comme un prompt** (`drain_notifications` → `_run_prompt_submit` dans `tui_gateway/server.py`) — donc Hermes persiste un message `role: "user"` disant `[IMPORTANT: Background process proc_… matched watch pattern "…"]`, indiscernable d'un message tapé. Le chat l'affichait dans la bulle utilisateur (seul le préambule cron avait un traitement), et la sidebar pouvait nommer/prévisualiser la session avec (Hermes construit le preview depuis le **dernier** message). **Fix** : parseur dédié `hermes-process-notice.ts` (les 4 formes de `format_process_notification` : watch match, fin de process, watch disabled, délégation async — plus un repli `update` pour un wording inconnu, qui reste une ligne process et jamais une bulle) → part `process` (`AgentChatProcessPart`) rendue par `ProcessNoticeItem`, disclosure repliée calquée sur `.agent-context-summary` (label + heure, notification verbatim en `<pre>` monospace au dépliage), `data-kind="failed"` légèrement appuyé sans devenir une carte d'erreur. Deux invariants : (1) le turn **garde `role: "user"`** — c'est ce que Hermes a stocké, et les heuristiques « l'agent doit une réponse » (spinner `hermesTurns.at(-1)?.role === "user"`, `shouldResumeSessionActivity`) en dépendent ; seul le rendu change ; (2) aucune action de tour sur ces lignes (ni copy, ni edit, ni branch) et `retryLastHermesUserTurn` saute les notices via `isProcessNoticeTurn`, sinon le retry resoumettait de la scaffolding machine ou devenait inerte. Le parseur tolère la forme aplatie/tronquée à 160 caractères des previews de session (`withProcessNoticeDisplay` dans `hermes-adapter.ts` : la ligne de session dit ce qui s'est passé, un titre déjà posé est conservé). Vérifié visuellement (clair/sombre, replié/déplié, viewport étroit) : le label peut porter un pattern choisi par l'agent, donc ellipse + `flex: 0 0 auto` sur l'heure. Tests : `hermes-process-notice.test.ts` (9), `agent-process-notice-turn.test.tsx` (3, rendu via `AgentChatTurnRow` désormais exporté), + 2 dans `agent-chat-runtime.test.ts` et 2 dans `hermes-adapter.test.ts`. Section « Background process notice » ajoutée à la galerie dev-tools. | Réappliquer le module + la part `process` (union, `partText`, branche du builder) + `ProcessNoticeItem` + le nettoyage sidebar ; garder les 2 invariants (role `user` préservé, aucune action de tour) et le repli `update`. Si un upgrade Hermes reformule `format_process_notification`, mettre à jour les fixtures du test — le repli évite la régression visuelle en attendant |
| `src-tauri/src/{hermes_bridge.rs, providers/mod.rs}` (**les images jointes atteignent enfin le modèle**, 2026-08-01) | **« L'analyse visuelle échoue » sur chaque photo jointe, alors que le modèle lit très bien les images.** Hermes décide par tour si une image jointe part en contenu image (`native`) ou est pré-décrite par `vision_analyze` (`text`) ; en mode `auto` il tranche via **models.dev**, qui ne connaît ni notre provider (`custom`, loopback) ni les ids de modèles de l'opérateur → décision *fail closed* vers `text` → `vision_analyze` encode la photo **en base64 dans le prompt** → `400 prompt_too_long` (vu dans `hermes/logs/errors.log`, images de ~2,4 Mo). Vérifié à la main : la même image en `image_url` coûte ~1,4k tokens et le modèle répond correctement, via le rail direct **et** via le sidecar. **Fix** : `providers::generation_model_supports_vision()` (patron exact de `generation_model_context_tokens` : lookup `june_api::list_models`, cache une entrée, `None` si catalogue injoignable) alimente `render_hermes_config`, qui écrit `model.supports_vision` **et** `agent.image_input_mode: native` — les deux sont nécessaires et ne se remplacent pas : `image_input_mode` route l'image du tour, `supports_vision` est la condition supplémentaire du fast-path natif de l'outil `vision_analyze` (`_should_use_native_vision_fast_path`, un provider `custom` n'étant dans aucune allowlist). Trois états assumés : `Some(true)` → natif (Hermes rétrécit et rejoue tout seul si l'image est trop lourde, cf. `_try_shrink_image_parts_in_messages`) ; `Some(false)` → `supports_vision: false` et **pas** de mode natif (le repli décrit-puis-envoie est correct pour un modèle texte) ; `None` → aucune clé écrite (ADR-0007 : la capacité vient du catalogue, jamais d'une supposition). `capabilities_include_vision` est le miroir Rust de `modelSupportsImageInput` (`src/lib/model-privacy.ts`) — le frontend décide *si* l'image part, ceci décide *comment* Hermes la porte ; garder les deux en phase. `sync_hermes_config` devient `async` (l'appelant `start_hermes_bridge_inner` l'était déjà). Tests : 3 sur le rendu (vision / texte / inconnu) + 1 sur la détection de capacité. | Réappliquer le helper providers + les 2 clés de `render_hermes_config` + l'`await` du call site ; garder les 3 états (surtout `None` = ne rien écrire) et le miroir avec `model-privacy.ts` |
| `src-tauri/src/hermes_image_fit.rs` (**nouveau**), `src-tauri/src/hermes_bridge.rs` (commande `hermes_bridge_image_for_model`), `src-tauri/src/lib.rs`, `src/lib/tauri.ts`, `src/lib/hermes-image-attach.ts` (`imageAttachByteBudget`), `src/components/agent/AgentWorkspace.tsx` (**une image jointe est redimensionnée pour tenir dans la requête**, 2026-08-02) | **« La lecture des images ne fonctionne toujours pas », alors que le routage natif de la ligne au-dessus marchait.** Le log le disait : `conversation turn: … msg='[2 images] …'` — les images partaient bien en contenu image — puis `400 prompt_too_long` en boucle, et une compression de contexte qui réduisait 36→15→10→8 messages **sans jamais faire baisser la taille**. Cause : une capture de 2,4 Mo pèse **3,2 Mo une fois en base64**, ce qui franchit d'un coup les **trois** garde-fous de taille, tous dimensionnés pour du *texte* : le plafond de corps du proxy loopback (`JUNE_PROVIDER_PROXY_MAX_BODY_BYTES`, 3 Mio — c'est **notre** proxy qui émettait le `prompt_too_long`, pas le provider) et les caps par chaîne / cumulés de june-api (`MAX_AGENT_STRING_CHARS` / `MAX_AGENT_TOTAL_STRING_CHARS`, 1,5 M caractères). L'image occupait tout le budget, donc compresser l'historique ne pouvait rien récupérer — d'où la boucle. **Mesuré avant de coder** : la même image en 2,4 Mo et en 188 Ko coûtent **exactement 2 919 tokens de prompt** et sont toutes deux décrites correctement (HTTP 200 sur le rail `/router`) — les octets en trop n'achètent rien au modèle, qui redimensionne sur sa propre grille avant de regarder. **Fix** : `fit_image_for_model` (module pur, testé) réencode l'image **au moment de l'attachement** — passthrough octet pour octet si elle tient déjà dans le budget (le texte d'une capture survit mieux en PNG lossless qu'en JPEG), sinon échelle de qualité JPEG 85→45 puis d'arête 1568→768, alpha aplati sur **blanc** (le jeter noircirait le fond d'une capture transparente et avalerait son texte sombre). Nouvelle commande `hermes_bridge_image_for_model` (distincte de `hermes_bridge_file_preview`, qui reste fidèle aux octets pour la vignette) ; le budget est **partagé sur le tour** (`imageAttachByteBudget` : 750 Ko divisés par le nombre d'images, plancher 80 Ko) puisque les caps se comptent par requête. Vérifié sur les deux fichiers réels de l'incident : 2 440 060 → 188 481 o et 2 393 569 → 259 443 o, soit 597 k caractères de base64 au lieu de 6,4 M. Effet de bord retrouvé : avec une image à 250 Ko la compression de contexte de Hermes redevient utile, alors qu'elle tournait à vide. **Reste non couvert** : l'outil `vision_analyze` de Hermes lit le fichier lui-même et l'encode sans passer par ce chemin — une image lourde que l'agent découvre seul (sans `@` ni glisser-déposer) peut encore franchir le plafond du proxy. | Réappliquer le module + la commande + le binding + `imageAttachByteBudget` et son câblage dans `attachPendingImages` ; garder le passthrough (ne pas réencoder par défaut : c'est ce qui préserve le texte des captures) et l'aplatissement sur blanc. MSRV 1.80 : pas d'`is_none_or` |
| `src/lib/agent-mentions.ts` (`quotedPath`), `src/test/agent-mentions.test.ts` (**un chemin nu dans le prompt fait ré-attacher l'original**, 2026-08-02) | **Suite directe de la ligne au-dessus : les images étaient bien réduites (259 Ko et 188 Ko, vérifié sur disque dans `hermes/images/`) et le tour échouait quand même en `prompt_too_long`.** Le runtime épinglé scanne le TEXTE du prompt (`extract_image_refs`, `agent/image_routing.py`) à la recherche de chemins absolus se terminant par une extension d'image et existant sur disque, puis les attache **en taille native** (`build_native_content_parts` : « Images are attached at their native size »). Notre bloc de mentions écrivait `Saved at /Users/.../Film_1/1img1.png` en clair → Hermes ré-attachait **les originaux** par-dessus nos copies ajustées : **+4 833 629 octets bruts, soit 6 444 838 en base64**, d'où un corps ~7 Mo contre 3 Mio de plafond. **Piège de diagnostic** : le premier test de la théorie a donné 0 correspondance parce qu'il utilisait le chemin de `uploads/` (sous `Application Support`, dont les **espaces** cassent la regex `_LOCAL_IMAGE_PATH_RE`) ; le vrai dossier de travail (`~/Documents/SubRosa/Film_1`) n'en a pas. Ne pas conclure sur un chemin d'exemple contenant un espace. **Second piège** : `length(content)` en SQL renvoyait 0 pour le message porteur — SQLite s'arrête au premier NUL et le contenu commence par `\x00json:`. Mesurer en Python (`len`), sinon l'historique paraît vide. **Fix** : `quotedPath` entoure **tous** les chemins de mentions de backticks — le runtime saute explicitement les correspondances en inline-code, donc c'est l'échappement documenté, et l'agent lit toujours le chemin. Vérifié en donnant le prompt réel à `extract_image_refs` du runtime installé : 0 ré-attachement. Test de non-régression `runtimeWouldReattach` (miroir fidèle de la regex + des spans de code) avec un cas « guard the guard » qui prouve qu'il sait échouer. | Réappliquer `quotedPath` et son usage sur les 3 genres de mention ; **ne jamais écrire un chemin nu dans le texte d'un prompt** si le fichier peut être une image. Si un jour on ajoute un bloc de prompt nommant des fichiers, lui appliquer la même règle |
| `src/lib/agent-mentions.ts`, `src/components/agent/composer/{mentionChip.ts, MentionChipView.tsx, MentionSuggestionList.tsx, suggestionPopover.ts}` (**nouveaux**), `src/components/agent/composer/{ComposerEditor.tsx, categoryChip.ts}`, `src/components/agent/AgentWorkspace.tsx`, `src/lib/{tauri.ts, agent-chat-runtime.ts}`, `src/styles/app.css`, `src-tauri/src/{hermes_working_dir.rs, lib.rs, hermes/june_context_mcp.py}` (**mentions `@` de documents**, 2026-08-01) | **Citer un document du dossier de travail sans le ré-importer.** `/file` (et le drag-drop) **importe** : copie dans le workspace Hermes, chip d'attachement, bloc de chemins en fin de prompt. Une mention **désigne** : le fichier est déjà dans le dossier de la session, l'agent ouvre le vrai fichier en place (pas de doublon, les modifications atterrissent là où l'utilisateur les cherchera). Deux invariants : (1) **une mention ne porte jamais le contenu** — un chemin absolu (ou un id de note) et l'agent lit avec ses outils ; inliner le texte ferait exploser le contexte sur un gros fichier et figerait un instantané périmé ; (2) **le périmètre s'arrête où s'arrête le bac à sable** — la racine est le working folder de la session (ou le workspace par défaut), c'est-à-dire la seule zone que Seatbelt re-autorise en écriture ; proposer un fichier hors de là promettrait une modification que le noyau refuserait. Backend : `list_agent_folder_entries` (`hermes_working_dir.rs`) — la racine passe par le même `validate_working_dir` que partout (secret stores / dossiers système / app data refusés), parcours en largeur borné (profondeur 6, 20 000 entrées visitées), exclusions build/deps/VCS, **dotfiles et symlinks jamais listés** (donc aucune entrée ne peut sortir de la racine validée), score nom > chemin puis chemin le plus court, requête vide = les plus récemment modifiés. Frontend : le `render` du popover de suggestions est **extrait** de `categoryChip.ts` vers `suggestionPopover.ts` et partagé par les deux palettes (`/` inchangée ; le host garde la classe `agent-category-menu-host`, sur laquelle l'éditeur teste « une palette est ouverte » pour Enter) ; extension Mention `@` (node `agentMention`, chips fichiers/dossiers/notes), `serializePlainText` rend `@nom` (la phrase reste lisible), `mentions()` sur le handle du composer, bloc de références ajouté au submit par `promptWithMentions` et masqué à l'affichage par `stripMentionPromptBlock` (patron du bloc d'attachements). Notes : nouvel outil MCP **`get_note`** (`june_context_mcp.py`) — une note mentionnée voyage par id, et l'agent la lit en entier au lieu d'un extrait de recherche. Vérifié visuellement (clair/sombre) : l'ellipse des chips a dû passer sur un span interne (`text-overflow` ne s'applique pas à la boîte flex du chip). Tests : `agent-mentions.test.ts` (9), `composer-mention-menu.test.tsx` (3, dont « me@example » n'ouvre pas la palette), 5 tests Rust sur le listing. | Réappliquer : le module + les 4 fichiers composer + la commande Rust (dans la liste `generate_handler!` **desktop** seulement) + `get_note` ; garder les 2 invariants (jamais le contenu, jamais hors racine) et la classe de host partagée. Si upstream retouche `categoryChip.ts`, réappliquer l'extraction du popover plutôt que de dupliquer le positionnement |
| `.github/workflows/{build-june-api.yml, june-api-watchdog.yml}` (**infra Phala d'upstream mise en manuel**, 2026-07-25 ; **les trois fichiers, `promote-june-api.yml` compris, sont supprimés le 2026-09-02** : un serveur que le fork n'a pas n'a pas besoin de workflows inertes, et `docs/index.md` le dit) | **Ces deux workflows pilotent le june-api *hébergé* d'upstream, que le fork n'a pas** (non-objectif assumé : le desktop lance `june-api` en sidecar local sur loopback, iOS l'embarque via `june-embed`). Leurs déclencheurs automatiques sont retirés, `workflow_dispatch` conservé — le fichier reste intact pour les re-merges et lançable à la main si le fork héberge un jour june-api. (1) `build-june-api` : construisait une image Docker de june-api, la poussait sur GHCR et la déployait sur une CVM Phala, à chaque push touchant `june-api/**`. **Rouge depuis la création du fork** : l'image s'appelle `ghcr.io/<owner>/june-api` et l'owner est `Irdanwen` — GHCR refuse les majuscules. Personne ne tire cette image, aucune CVM n'existe. Si un jour on le réactive : passer l'owner en minuscules d'abord. (2) `june-api-watchdog` : `cron: */30` sondant `https://june-api.opensoftware.co/healthz`, c'est-à-dire **la prod de June, pas la nôtre** — 48 réveils par jour pour surveiller l'infra de quelqu'un d'autre, et surtout il **ouvre une issue sur CE dépôt** quand la sonde échoue (des rapports de panne qu'on ne peut pas traiter). Pour le réactiver : pointer `PROD_BASE_URL` sur notre instance et remettre le cron. `promote-june-api` était déjà `workflow_dispatch` seul, donc inerte : laissé tel quel. | Ne pas réintroduire les blocs `on: push` / `on: schedule` lors d'une synchro upstream : upstream les a légitimement, nous non |
| `src/app/App.tsx`, `src/components/sidebar/Sidebar.tsx`, `src/main.tsx` (Studio, 2026-07-04) | Vue « Studio » : cas `"studio"` dans `SidebarView`/`tabMeta`/le switch de rendu, bouton nav + quick command sidebar, import `styles/studio.css` | Réappliquer les 3 hooks (additifs) |
| `src-tauri/tauri.conf.json` (Studio) | Scope assetProtocol `$APPDATA/studio-media/*` (affichage des fichiers de la galerie via `convertFileSrc`) | 1 entrée de scope |
| `src-tauri/tauri.conf.json` (CSP, Python du téléphone, ADR-0086, 2026-10-08) | `script-src` garde `'wasm-unsafe-eval'` (Pyodide) et la CSP gagne `worker-src 'self' blob:` : le worker Python démarre d'un blob (`src/lib/python/worker-url.ts`) pour hériter de la politique de la page, car Tauri n'envoie l'en-tête CSP qu'avec le HTML et un worker chargé depuis son URL tournait sans aucune politique. Épinglé par `src-tauri/tests/csp.rs` et `src/test/tauri-csp.test.ts`. | Garder les deux sources ; ne jamais élargir `worker-src` |
| `src-tauri/tauri.conf.json` (CSP, mixage, 2026-10-21) | `connect-src` gagne `asset: http://asset.localhost blob:` : un mixage (l'étape « Mixage son », le mixage hors ligne d'un film dans `src/lib/studio/assemble.ts`) lit les octets de ses sons par `fetch` pour les décoder, et `fetch` relève de `connect-src`, pas de `media-src`. Les sons de la galerie arrivent en URL d'asset sur le bureau et en URL d'objet sur le téléphone : tous étaient refusés, l'étape répondait « Un des sons n'a pas pu être lu » et le film retombait sans le dire sur le mixage en direct. Ces sources n'atteignent aucun hôte (le scope de l'asset protocol borne les fichiers). Épinglé par `src-tauri/tests/csp.rs` et `src/test/tauri-csp.test.ts`. | Garder les trois sources ; aucune autre que boucle locale, IPC et fichiers de l'app |
| `package.json` (Studio) | Dépendance `@xyflow/react` (canvas de workflows) | Additif |
| `src-tauri/src/{lib,domain/types}.rs`, `src-tauri/src/db/{migrations,repositories}.rs`, `src-tauri/src/agent_lite/mod.rs`, `src-tauri/src/hermes_bridge.rs`, `src-tauri/src/hermes/june_context_mcp.py`, `src/components/agent/AgentWorkspace.tsx`, `src/components/mobile/screens/{AgentScreen,SettingsScreen}.tsx`, `src/components/settings/AppSettings.tsx`, `src/components/sidebar/Sidebar.tsx`, `src/lib/tauri.ts`, `src/styles/mobile.css` (**Mémoire inter-conversations**, 2026-07-10) | Système de mémoire façon Venice Memoria (voir `docs/adr/0009-local-cross-conversation-memory.md`) : table `memories` (migration 010) + méthodes repository, module `src-tauri/src/memory/` (réglages `memory.json`, commandes CRUD + `memory_extract`, extraction tous les 3 tours assistant, injection `prompt_block`, recall hybride LIKE+cosinus/RRF avec embeddings BGE-M3 appelés en direct sur Carpe Diem). Injection : bloc « User memory » dans `sync_june_soul` (desktop, + section `JUNE_SOUL_CONTEXT_MD` étendue) et dans le system prompt d'agent-lite (mobile, chaque tour). Outils de rappel : `search_user_memories` dans `june_context_mcp.py` (gaté par argv `--memory=off`) et `search_memories` dans agent-lite. Déclencheur desktop : `noteAssistantTurnCompleted` (`src/lib/memory.ts`) branché sur l'événement terminal d'`AgentWorkspace`. UI : onglet Settings « Memory » (desktop) + section Memory mobile. | Réappliquer : migration+repo, `pub mod memory` + 8 commandes dans **les deux** `generate_handler!`, hook agent_lite, param `user_memory` de `sync_june_soul`, arg mémoire du MCP context, trigger AgentWorkspace, entrées UI |
| `src-tauri/src/hermes_bridge.rs`, `src-tauri/src/agent_lite/mod.rs`, `src-tauri/src/hermes/june_context_mcp.py`, `src-tauri/src/lib.rs`, `src/components/agent/AgentWorkspace.tsx`, `src/components/mobile/screens/AgentScreen.tsx` (**Personnalisation, discussions passées, sources de mémoire**, 2026-10-07) | ADR-0081. Bloc de personnalisation (`src-tauri/src/personalization/`) et extraits des autres discussions (`memory/past_chats.rs`) injectés aux deux coutures mémoire : la section personnelle du SOUL (marquée, réécrite en place à l'enregistrement) et le prompt d'agent-lite (chat par défaut seulement). Outil `search_past_chats` (agent-lite + MCP, gaté par `--memory=off` / `--past-chats=off`). Sources de mémoire par tour/session (migration 044, `memory/sources.rs`), puce mobile et indicateur desktop. | Réappliquer : `soul_section_for_app` à la place de `prompt_block_for_app` dans le spawn, `context_mcp_args` dans `render_context_mcp_entry`, `sources::block_for_turn` + `default_chat_context` + l'outil dans agent-lite, 4 commandes dans **les deux** `generate_handler!`, une ligne de montage dans AgentWorkspace et AgentScreen |
| ~~`src-tauri/src/videomaker/**`, `src/lib/films/**`, `FilmStudio`/`FilmDirectorPanel`/`FilmProduceControl`/`VideomakerSettings`, deps `hex`/`k256`/`sha3`, 33 commandes desktop~~ (**retiré le 2026-08-24**) | La production de films via un studio distant a été supprimée (ADR-0029). Ce qui a été rendu au passage : trois dépendances cryptographiques, 33 entrées de la liste desktop de `generate_handler!`, et la CSP resserrée — `img-src`/`media-src` ne portent plus `https:`, qui n'existait que pour les URLs signées du studio. Rien à re-mergier. | Si un sync amont ramène quoi que ce soit de tout cela, `repository-hygiene.yml` échoue |
| ~~`src-tauri/src/hermes/june_films_mcp.py`~~ (**retiré le 2026-08-24**) | Le MCP `june_films` a été supprimé avec le studio distant (ADR-0029). Remplacé par `june_studio_mcp.py` (ligne dédiée plus bas). Rien à re-mergier : si un sync amont le ramène, `repository-hygiene.yml` échoue. |
| ~50 fichiers `src/**` (composants + `lib/`) | Rebrand des **chaînes visibles** « June »→« Sub Rosa » (identifiants techniques laissés : `june://`, `JUNE_*`, clés `os-june:*`, noms de symboles) | Conflits attendus ; garder « Sub Rosa » dans le texte visible |
| ~14 fichiers `src/test/**` | Assertions alignées sur la copie rebrandée ; 3 tests App ajoutent le mock `carpeDiemSidecarStatus` | Aligner sur le texte fork |
| `src-tauri/src/hermes_bridge.rs`, `src-tauri/src/lib.rs`, `src/components/agent/AgentWorkspace.tsx`, `src/lib/tauri.ts`, `src/styles/app.css`, `src/test/agent-workspace.test.tsx` (**Dossier de travail par session**, 2026-07-19, [ADR-0014](docs/adr/0014-per-session-working-folder.md)) | L'utilisateur choisit **par nouvelle session** le dossier où l'agent travaille (chip « App workspace » à côté du picker Sandboxed dans le hero). Backend : `StartHermesBridgeRequest.cwd` (mort) remplacé par `working_dir: Option<WorkingDirRequest>` tri-état (aucune préférence / workspace par défaut / dossier requis) ; **restart-on-mismatch** du processus du mode quand le dossier vivant diffère ; `prepare_sandbox`/`build_sandbox_profile` prennent le dossier **validé** en grant d'écriture dédié + **deny file-write\* final sur les stores de credentials** (SBPL last-match-wins, testé au niveau kernel) ; `environment_hint_for_spawn` (→ `Option<String>`) annonce le dossier ; `HermesBridgeConnection.working_dir` (canonique, `None` = défaut) ; racines snapshot/download du panneau Fichiers étendues aux dossiers actifs ; TUI debug reçoit `working_dir` (profil + `cd`). Frontend : routage à l'envoi comme le mode (localStorage `june.agent.sessionWorkingDirs`), fallback + notice si le dossier a disparu (le backend refuse **avant** de stopper le processus → réutilisation du runtime défaut sans 2e start), chip session-bar « reveal », menu récents (revalidés à chaque usage), confirm des dossiers larges (Documents/Desktop/Downloads). | Réappliquer : le tri-état + restart dans `start_hermes_bridge_inner`, les params `working_dir` (sandbox/hint/TUI/connection), le deny d'écriture secrets, l'enregistrement des 2 commandes `hermes_working_dir::*` (liste desktop uniquement), le câblage AgentWorkspace (submit + ensureHermesGateway + chip/menu/dialog/notice/bar) ; les fichiers ajoutés (ci-dessous) sont fork-only |

| `june-api/crates/{domain,config}/src/lib.rs`, `june-api/crates/providers/src/venice.rs`, `june-api/crates/services/{pricing,agent_chat,charge_flow,note_generate,dictate}.rs`, `june-api/crates/api/src/handlers/agent.rs`, `src-tauri/src/{june_api,lib,hermes_bridge}.rs`, `src/components/agent/{AgentWorkspace,SessionUsagePanel}.tsx`, `src/lib/tauri.ts`, `src/styles/app.css` (**Cache de prompt Carpe Diem**, 2026-08-21, [ADR-0023](docs/adr/0023-cache-telemetry-crosses-the-sidecar-as-headers.md)) | L'operator sert une part du prompt depuis son cache et la facture moins cher ; le fork le lisait nulle part. `TokenUsage` gagne 4 champs (`cached_tokens`, `cache_creation_input_tokens`, `cache_saved_usdc_micro`, `cost_usdc_micro`) lus **lâchement** dans les deux chemins de parsing (`token_usage_from_value` + `ChatCompletionUsage`) ; le handler `/v1/chat/completions` republie le métrage en 6 en-têtes additifs `x-june-*` (le desktop streame le corps vers Hermes et ne doit pas le bufferiser) ; `ModelPriceConfig.cache_input_credits_per_million_tokens` + `CarpeDiemPricingRow.cacheInputPrice` (**`Option` de bout en bout** — le tarif est OMIS pour la plupart des modèles, un `None` ne doit jamais disqualifier un modèle du catalogue) et `price_token_usage` facture 3 composantes. Garde-fou `price_settled_work` : une erreur de tarification **après** un appel upstream réussi ne jette plus la réponse (3 sites). Fenêtre de conversation à **deux marques** (`AGENT_PROXY_MAX_MESSAGES` 64 / `AGENT_PROXY_KEEP_MESSAGES` 48) : tronquer par blocs garde le préfixe stable ~15 tours sur 16. Test de **stabilité binaire du SOUL** (`the_soul_is_byte_stable_across_runs_with_the_same_inputs`) — c'est l'invariant dont dépend tout le bénéfice. **Addendum même jour** : la table de prix ne **facture rien** dans cette distribution (`JUNE__LOCAL_DEV__ENABLED` câble `LocalDevOsAccountsClient`, dont `charge` rend toujours `Credits(0)`, et aucun composant de `src/` ne lit `credits_charged`). Ses deux rôles vivants sont ailleurs et sont maintenant nommés dans le code : **liste blanche de modèles** (`require_priced_model` tourne AVANT l'appel upstream → 422 `model_not_priced` = modèle *inutilisable*, pas seulement non facturé) et **ligne de prix du sélecteur** — d'où `cache_input_credits_per_million_tokens` propagé jusqu'à `ModelPickerDialog` (`$1.40 input / $5.50 output per 1M tokens ($0.26 cached input)`, sous-centime lisible). Corollaire : `price_settled_work` est de la défense en profondeur, pas un correctif — le portillon rend le mode d'échec inatteignable. | Réappliquer : les 4 champs + les 2 lectures, les 6 en-têtes, le champ `Option` de prix (ne **jamais** l'ajouter au test « modèle non tarifé » de `carpe_diem_model_config`) propagé sur les 4 couches de DTO jusqu'au sélecteur, les 3 `price_settled_work`, les 2 marques de fenêtre, la prop `fetchCacheStats` du panneau + son injection dans AgentWorkspace ; les fichiers ajoutés (ci-dessous) sont fork-only |
| `june-api/Cargo.toml` + `crates/{domain,providers,services,api}/Cargo.toml` (dépendances `bytes`, `futures-core`, `futures-util`, déjà dans le lock), `june-api/crates/domain/src/lib.rs`, `june-api/crates/providers/src/{venice,lib}.rs`, `june-api/crates/services/src/{agent_chat,charge_flow}.rs`, `june-api/crates/api/src/handlers/agent.rs`, `june-api/crates/api/tests/http_boundary.rs`, `june-api/crates/embed/src/lib.rs`, `src-tauri/src/{june_api,lib,hermes_bridge,agent_lite/mod,ask/mod,note_ai/mod}.rs`, `src/components/{mobile/screens/AgentScreen,assistants/AssistantChat}.tsx`, `src-tauri/Cargo.lock` (**le sidecar streame le chat agent**, 2026-09-25, [ADR-0063](docs/adr/0063-the-sidecar-streams-agent-chat.md)) | **Le premier token n'arrivait qu'à la fin de la génération** : `complete_raw_once` lisait tout le corps (`response.bytes()`), le service facturait, puis le handler répondait — le shell streamait déjà vers Hermes, mais n'avait rien à streamer. Sur un tour d'agent (outil → nouvelle complétion → …) l'attente = durée totale × nombre d'étapes. Désormais, **si le client demande `stream:true` ET que l'amont répond 2xx `text/event-stream`**, le provider relaie le flux tel quel (`agent_chat_stream.rs`, ajouté) avec un scanner ligne à ligne (découpe sur l'octet `\n`, frame coupée entre chunks tolérée, une seule ligne partielle ≤ 256 KiB, seules les lignes contenant `"usage"` sont parsées, dernier `usage` non nul retenu via `token_usage_from_value` passé `pub(crate)` ; `usage_from_sse` réutilise ce scanner). Domaine : `AgentChatCompleter::complete` rend `AgentChatResponse` = `Buffered(AgentChatCompletion)` (struct inchangée, `.into()`) \| `Streamed(AgentChatStream { body, content_type, provider, usage: future })`. Service : autorisation AVANT l'appel (inchangé) ; un flux est rendu tout de suite et une tâche attend l'usage puis `price_settled_work` + `clamp_to_cap` + `settle_charge` (passé `pub(crate)`), même clé d'idempotence ; **flux abandonné = facturé sur l'usage vu (souvent 0)**, choix documenté. Handler : `Body::from_stream`, content-type amont, **pas d'en-têtes `x-june-*`** sur ce chemin (le chemin bufferisé les garde). Retries/backoff/rejeu sans `stream_options` inchangés (décidés sur le statut, avant tout octet) ; erreur de lecture en cours de flux = rapport d'usage puis **item d'erreur** (le corps passe en `Result<Bytes, io::Error>`, hyper coupe le chunked sans terminateur), jamais de rejeu côté sidecar ; `TCP_NODELAY` via `tap_io` dans `june-embed::serve_config` ; pas de warn « no usage frame » sur un flux abandonné (Arrêter). `/router` (JSON → synthèse SSE) et clients non-stream inchangés. Shell : `carpe_diem/stream_usage.rs` (ajouté) lit l'usage dans la dernière frame quand les en-têtes manquent (en-têtes prioritaires), `sse_lines.rs` (ajouté) découpe les SSE sur les octets pour agent-lite, ask et note_ai (un « é » coupé entre deux chunks devenait U+FFFD), agent-lite ignore un `index` de tool_call ≥ 64, et le proxy sérialise le corps une seule fois. **Un flux n'est une réponse que s'il dit qu'il a fini** (`finish_reason` ou `[DONE]`, `sse_lines::CompletionFrames`/`read_content`) : sinon `reply_cut_off`, jamais une réponse courte ni un tool call aux arguments tronqués ; agent-lite rejoue une fois l'itération dont le corps casse (verrouillage d'écran) après avoir envoyé au webview un `retract` (unités UTF-16, `src/lib/agent-lite-delta.ts`) ; le proxy Hermes termine un flux cassé par une frame `data: {"error":…}` (`stream_relay.rs`). | Réappliquer : le type `AgentChatResponse` + ses `From` (domain), la branche « client stream + amont SSE » en tête de la lecture du corps dans `complete_raw_once` (juste après le test de statut, AVANT `response.bytes()`) + `.into()` sur le chemin bufferisé, `usage_from_sse` via le scanner, le `match` du service et l'enum `AgentChatOutput`, le `match` du handler ; tout mock `AgentChatCompleter` venu d'upstream doit rendre `.into()`. Si upstream touche à `complete_raw_once`, garder la branche de relais avant la lecture du corps |

> **Note deep-link scheme** : la registration OS (tauri.conf) est `subrosa`. Le callback OAuth OS Accounts
> (`osjune://…` dans `os_accounts.rs`) est **inutilisé** en mode local (OS Accounts = hors périmètre) et laissé
> tel quel pour minimiser le diff + éviter la casse des tests. À aligner si OS Accounts est un jour réactivé.

| `src/components/agent/AgentWorkspace.tsx`, `src/lib/simple-markdown.tsx`, `src/components/mobile/screens/AgentScreen.tsx`, `src-tauri/src/{hermes_bridge.rs, agent_lite/mod.rs, lib.rs}`, `src/lib/agent-chat-gallery.ts`, `src/styles/app.css` (**blocs de chat**, 2026-08-21, [ADR-0024](docs/adr/0024-chat-blocks-are-in-band-fenced-json.md)) | **Cartes riches dans les réponses** : les deux renderers markdown interceptent les fences `subrosa:<kind>` (payload JSON versionné, parse dans `src/lib/chat-blocks.ts` ajouté) et montent une carte (`ChatBlockView`), squelette sur fence non fermé pendant le stream (prop `streaming` threadée : `MarkdownContent`/`renderMarkdownBlocks` desktop, `SimpleMarkdown`/`TypewriterMarkdown` mobile), dégradation en bloc de code sinon. Les ancres markdown des deux renderers passent par la nouvelle commande `open_external_url` (les webviews jettent `target=_blank`). Prompts : paragraphe « Link cards » dans `SYSTEM_PROMPT` agent-lite + `JUNE_SOUL_BLOCKS_MD` dans les DEUX assemblages soul. Galerie dev : section « Chat block: link card ». | Réappliquer : la branche fence des deux renderers (desktop : capturer l'info string, aujourd'hui ignorée upstream) + le threading `streaming`, l'onClick des ancres, la note soul dans les deux `format!`, le paragraphe agent-lite, `open_url::open_external_url` dans les **2 `generate_handler!`** |

| `june-api/crates/{domain/src/lib.rs, api/src/{handlers/web.rs, state.rs, lib.rs}, services/src/lib.rs, providers/src/lib.rs, embed/src/lib.rs, api/tests/http_boundary.rs}`, `src-tauri/src/{hermes_bridge.rs, agent_lite/mod.rs, lib.rs}`, `src-tauri/src/hermes/june_web_mcp.py`, `src/lib/tauri.ts`, `src/components/mobile/screens/AgentScreen.tsx` (**carte lieux : /v1/web/places + places_search + render_map_card**, 2026-08-21, [ADR-0024](docs/adr/0024-chat-blocks-are-in-band-fenced-json.md)) | **Bloc `subrosa:places`** : endpoint additif `/v1/web/places` (trait domaine `PlacesSearcher`, service sans metering — OSM gratuit —, provider Nominatim avec UA + rate-limit 1 req/s + cache 24 h imposés par la politique OSM), outil `places_search` sur les deux shells (MCP `june_web` + bras proxy `/v1/web/places` dans hermes_bridge ; branch + tool def + `summarize_places_results` + stage `searching-places` dans agent-lite), commande partagée `render_map_card` (tuiles OSM assemblées par Rust → data URL, cache disque 30 j, retina zoom+1 ; **2 `generate_handler!`**), prompts étendus (paragraphe Place cards mobile + soul). | Réappliquer : la verticale june-api (additive, aucun contrat existant touché), le bras proxy, l'outil MCP, la branch agent-lite + const `PLACES_SEARCH_RESULTS`, `map_render.rs` dans les 2 listes, l'union `stage` de tauri.ts + `STAGE_TEXT` mobile |

| `june-api/crates/{domain/src/lib.rs, services/src/places.rs, api/src/handlers/web.rs, embed/src/lib.rs, api/tests/http_boundary.rs}`, `src-tauri/src/{june_api.rs, hermes_bridge.rs, agent_lite/mod.rs, lib.rs}`, `src/components/settings/AppSettings.tsx`, `src/components/mobile/screens/ConnectionScreen.tsx`, `src/test/mobile-settings.test.tsx` (**lieux premium : clé Google par requête + photos**, 2026-08-21) | **Provider Google Places (New) derrière le même trait** : la clé de l'utilisateur voyage PAR REQUÊTE (header `x-places-google-key`, pattern provider_credentials — jamais de config june-api, jamais de restart), lue du keychain par `june_api::forward_places_request` (agent-lite) et `forward_places_tool` (proxy Hermes : la clé est posée sur le hop sortant, jamais visible du MCP ni de l'agent). `PlacesService` route keyless/keyed sur présence de clé ; `PlaceResult.photo_ref` additif. Photos : commande `places_photo_data_url` (module `places.rs` app) — Rust appelle Google directement avec la clé keychain, data URL en cache disque, la clé n'atteint jamais le DOM. Réglages : section « Place search » (desktop onglet Carpe Diem, mobile ConnectionScreen) — seule la PRÉSENCE de clé traverse l'IPC. Prompts : `photoRef` rejoint la liste copy-verbatim. Test mobile-settings adapté (2 formulaires de clé). | Réappliquer : la verticale keyed (header→service→provider), les 2 forwards à clé, `places.rs` + ses 4 commandes dans les **2 `generate_handler!`**, les 2 sections réglages, le scoping `within(form)` du test |

| `src/lib/{chat-blocks.ts, map-projection.ts}`, `src/components/chat-blocks/{ChatBlockView.tsx, PlacesCard.tsx}`, `src/app/App.tsx`, `src/app/mobile/MobileApp.tsx`, `src-tauri/src/{agent_lite/mod.rs, hermes_bridge.rs}`, `src/lib/agent-chat-gallery.ts` (**blocs de chat phase 4 : carte interactive lite + bloc subrosa:notes**, 2026-08-22) | **Carte interactive sans lib JS** : boutons de zoom ±1 et pan à la souris (translation CSS live du layer image+épingles, re-rendu au relâcher ; les épingles se projettent sur la vue qui a produit l'image visible, jamais sur la cible — zéro dérive pendant le rendu en vol ; tactile exclu volontairement, le drag doit rester le scroll de la conversation). `unproject`/`panCenter` ajoutés à map-projection (round-trip testé). **Bloc `subrosa:notes`** : les notes citées deviennent des cartes qui NAVIGUENT dans l'app via l'événement fenêtre `june:open-note-from-chat` (`chat-blocks-nav.ts` ajouté) — App.tsx → `handleSelectNote`, MobileApp → `openNote` (le détail se pousse par-dessus l'onglet Chat). Ids de notes validés `[\w-]{1,64}`. Prompts « Note cards » sur les deux shells (ids verbatim des outils, jamais inventés). | Réappliquer : la machine mapState/targetView/dragOffset de PlacesCard (l'invariant : épingles projetées sur la vue RENDUE), les 2 listeners racine, le kind notes + sa nav, les 2 paragraphes de prompt |

| `src/app/App.tsx`, `src/app/mobile/MobileApp.tsx`, `src-tauri/src/lib.rs`, `src-tauri/src/{carpe_diem/jobs.rs, carpe_diem/workflow_runs.rs, dictation_mobile.rs, agent_lite/mod.rs}`, `src-tauri/gen/apple/{Podfile, project.yml, os-june_iOS/Info.plist}`, `src/test/ios-privacy-usage.test.ts` (**socle : routeur de destinations**, 2026-08-22) | Le schéma `subrosa://` était déclaré dans 4 fichiers et traité nulle part (aucun `on_open_url`, zéro route) et les **taps de notification n'étaient pas gérés** : même problème, même réponse. `subscribeToDestinations` (nouveau `src/lib/destinations.ts`) câble les 3 sources — URL de lancement, `onOpenUrl` à chaud, `onAction` de notification — vers un handler par shell (abonnement **mount-once** : un ré-abonnement relit l'URL de lancement et re-navigue ; le handler vit dans un ref rafraîchi au render). Les 4 notifications Rust portent leur adresse dans `extra.destination` (miroir `src-tauri/src/destinations.rs`). Piège de parsing corrigé : `new URL` normalise `note/../../etc` en `/etc` — on rejette `..` sur la chaîne brute et on n'accepte qu'un seul segment. Au passage : cible morte `os-june_macOS` supprimée du Podfile, et la dérive de version iOS (plist 1.30.0 vs project.yml 1.0.5) corrigée + épinglée par test. | Réappliquer : `destinations.ts`/`destinations.rs`, les 4 `.extra(...)`, les 2 effets mount-once, le durcissement du parseur |

| `src-tauri/src/{lib.rs, build.rs, db/migrations.rs, db/repositories.rs, domain/types.rs, hermes_bridge.rs, agent_lite/mod.rs}`, `src-tauri/src/hermes/june_context_mcp.py`, `src-tauri/{Cargo.toml, Info.plist}`, `src-tauri/gen/apple/{project.yml, os-june_iOS/Info.plist}`, `src/{app/App.tsx, app/mobile/MobileApp.tsx, lib/tauri.ts, components/note-editor/NoteEditor.tsx, styles/app.css}` (**contexte agenda**, 2026-08-22, [ADR-0025](docs/adr/0025-the-calendar-is-context-on-a-note.md)) | **L'app lit l'agenda sans jamais devenir un agenda.** Les specs 001/002 excluent explicitement « calendar » et « meeting object » : la décision est respectée à la lettre — 3 colonnes nullables sur `notes` (`calendar_event_id`, `scheduled_start`, `attendees_json`), **aucune table, aucun écran, aucun nom nouveau**. `src-tauri/src/calendar.rs` (ajouté) lit EventKit via `objc2-event-kit` — **un seul module pour macOS ET iOS** —, règle de rattachement pure et testée (T−10/T+15, événement déjà en cours, jamais un all-day), `match_recording` → One (rattache en silence + nomme la note si elle est vide) / Ambiguous (on DEMANDE, une fois) / None (comportement d'avant). Permission demandée au premier enregistrement, jamais au lancement ; refus = silence. Outil `search_calendar` sur les deux shells (agent-lite + MCP `june_context`, qui reçoit désormais `--proxy=` et est synchronisé APRÈS le MCP web) : **récupération, jamais d'injection du planning**. `request_access_blocking` volontairement non-async (les `Retained` objc2 ne sont pas `Send`). Clés `NSCalendars*UsageDescription` dans les 3 fichiers + test. | Réappliquer : `calendar.rs` + les 7 commandes dans les **2 `generate_handler!`**, le lien EventKit dans build.rs, les 3 `ensure_column`, l'ordre context-après-web dans le spawn, l'argv `--proxy=`, la note soul étendue |

| `src-tauri/src/{lib.rs, background.rs, commands.rs, db/migrations.rs, db/repositories.rs, destinations.rs, calendar.rs}`, `src-tauri/migrations/013_briefs.sql`, `src-tauri/tests/{briefs.rs, processing.rs}`, `src/{lib/tauri.ts, components/settings/AppSettings.tsx, components/mobile/screens/SettingsScreen.tsx, components/note-editor/NoteEditor.tsx, styles/app.css}` (**les moments : brief, récap, récap parlé**, 2026-08-22) | **Les deux seuls moments où l'app parle en premier.** `moments.rs` (ajouté) : le **brief** 10 min avant une réunion (planifié en LIGNE DURABLE relue par le sweep — jamais un timer, ADR-0018 ; une par réunion via l'index unique, plafond 6/jour qui ne compte QUE les livraisons), et le **récap** quand une note est prête (posté depuis Rust : la webview est gelée quand une longue transcription finit). **Règle du silence** : un créneau solo, un all-day, une réunion déjà commencée, ou des notes qui ne disent rien des participants ⇒ `skipped`, et le sentinel `NOTHING` du modèle est une réponse valide (le filtre du contexte vide se déclenche AVANT de payer un appel). Taps routés par le socle : un brief démarre l'enregistrement, un récap ouvre la note. Réglages `moments.json` (miroir `OnceLock<Mutex>` comme memory) exposés sur les 2 shells — **brief OFF par défaut** (rien ne doit se mettre à parler à qui n'a pas dit oui), récap ON. **Récap parlé** : `note-speech.ts` (markdown → texte prononçable, tables/code jetés, cap 4000 car car la TTS est facturée au caractère, blob URL jamais data: pour WKWebView) + bouton `ListenButton` dans le NoteEditor partagé. | Réappliquer : `moments.rs` + les 2 commandes dans les **2 `generate_handler!`** + `moments::setup`, `crate::moments::tick` dans le sweep, l'`announce_note_ready` du task de traitement (app handle threadé dans `finish_recording_session`), la migration 013 (**aucun `;` dans les commentaires**), les 2 sections de réglages |

| `src-tauri/src/{lib.rs, db/migrations.rs, db/repositories.rs, Cargo.toml, hermes_bridge.rs, agent_lite/mod.rs}`, `src-tauri/migrations/014_agent_actions.sql`, `src-tauri/{Info.plist}`, `src-tauri/gen/apple/{project.yml, os-june_iOS/Info.plist}`, `src/{lib/chat-blocks.ts, lib/tauri.ts, components/chat-blocks/ChatBlockView.tsx, styles/app.css}` (**actions proposées**, 2026-08-22, [ADR-0024](docs/adr/0024-chat-blocks-are-in-band-fenced-json.md)) | **L'agent propose, l'utilisateur tape, et alors seulement ça se fait.** Bloc `subrosa:proposal` + registre d'actions typées (`reminder`, `event`, `note`) : UNE seule surface de confirmation, ajouter un type = un bras dans `actions.rs` + une icône, jamais un écran. **Le problème résolu** : un message est immuable, donc l'état « fait » ne peut pas vivre dans le texte — sinon rouvrir la conversation repropose la même action. La table `agent_actions` (unique sur proposal_id+action_id) est la vérité, la carte la lit au montage (ADR-0018 appliqué à l'interface). Ligne écrite **seulement en cas de succès** : un échec laisse honnêtement le bouton, avec la raison à côté. Écritures EventKit (`EKReminder`/`EKEvent`, permission d'écriture demandée au moment du tap, sélecteurs iOS 17 vs 15 via `respondsToSelector`) + `NSReminders*UsageDescription` dans les 3 fichiers + test. Un bloc sans `proposalId` est refusé (nulle part où enregistrer). | Réappliquer : `actions.rs` + les 2 commandes dans les **2 `generate_handler!`**, la migration 014 (**pas de `;` en commentaire**), le kind `proposal` du parseur, `ProposalCard`, les 2 paragraphes de prompt |

| `src-tauri/src/{lib.rs, background.rs, commands.rs, Cargo.toml}`, `src/components/settings/{AppSettings.tsx, MomentsSettingsSection.tsx}`, `src/components/mobile/screens/SettingsScreen.tsx`, `src/lib/tauri.ts`, `src/styles/app.css` (**être joignable : Spotlight + automatisations**, 2026-08-22) | **Spotlight** (`spotlight.rs` ajouté) : les notes trouvables depuis la recherche système, via `objc2-core-spotlight` — **aucun Swift, aucune cible d'extension**, exactement le patron des autres ponts natifs. Chaque item porte `contentURL = subrosa://note/<id>`, donc un résultat s'ouvre par le routeur du socle. **La question de vie privée est posée, pas supposée** : titres + dates indexés par défaut, **corps de note seulement sur opt-in explicite** (l'index système n'est pas le stockage de l'app et survit à celui-ci) ; couper l'indexation SUPPRIME ce qui y est déjà. Réindexation dans le sweep + après génération d'une note, `forget()` sur les deux commandes de suppression (un résultat ne doit jamais survivre à sa note). **Automatisations** : le routeur rend déjà chaque destination pilotable depuis Shortcuts (action « Open URL ») — les 3 adresses (`record`, `dictation`, `chat?q=`) sont listées et copiables dans les réglages des 2 shells, ce qui est la valeur d'App Intents pour ces verbes, sans Swift. **App Intents / Live Activity NON faits, et pourquoi** : les deux exigent du Swift dans une cible (le projet n'en a aucun), un **app group** (entitlement → capability à activer dans le portail développeur) et, pour la Live Activity, une **cible d'extension `.appex`** avec sa propre signature. La lane iOS signe en provisioning cloud (`-allowProvisioningUpdates`) : un changement d'entitlement peut casser la release, et rien ici ne permet de le vérifier sans build device. À ouvrir comme un chantier propre, pas comme une phase. | Réappliquer : `spotlight.rs` + les 2 commandes dans les **2 `generate_handler!`** + `spotlight::setup`, le `reindex_all` du sweep, les 2 `forget()`, la section Automatisations |

| `src/components/agent/AgentWorkspace.tsx`, `biome.json` (**hooks de session Hermes partagés**, 2026-10-23, lot C0.3 du plan Code) | La consommation de la passerelle sort du composant vers `src/lib/hermes-control-plane/use-*.ts`, sans changer le comportement : `useLiveEventBuffer` + `useSessionStream` (abonnement par session qui survit au tour, ADR-0016, classement par `classifyHermesEvent` vers les stores, garantie de livraison des steers, reprise après coupure du socket), `useSessionActivity` + `useSessionRunReconciler` (working/waiting/appels d'outil, règle des deux absences de `session.active_list`, poll de 2,5 s), `useHermesGateways` (une passerelle par mode, `resolveRuntimeSession` avec mémo, éviction et repli bac à sable), `useSessionCommands` (`runPromptTurn` avec rejeu unique sur session disparue, steer, stop, stop d'un sous-agent), `useSessionApprovals` (approval, clarify, sudo, secret). Le composant les appelle et garde par callbacks ce qui est à lui (mémoire, conseil, rapports d'incident, bulles optimistes, rendu d'un steer non consommé). `biome.json` déclare les résultats stables de ces hooks pour `useExhaustiveDependencies`. AgentWorkspace.tsx : 13 084 → 11 859 lignes. | Un correctif upstream dans `attachHermesSessionEventListener`, `submitHermesSession` (à partir de `setSessionWorking(storedSessionId, true)`), `resolveRuntimeSession`, `recoverFromGatewayClose`, `reconcileWorkingSessionsAgainstRuntime`, `respondTo*`, `steerActiveSession` ou `stopHermesSession` se reporte dans le hook correspondant ; le reste du composant se fusionne comme avant |

## Fichiers ajoutés par le fork (préférés)

| Fichier | Rôle |
|---|---|
| `src/lib/hermes-control-plane/use-{session-stream,session-activity,hermes-gateways,session-commands,session-approvals}.ts`, `session-errors.ts`, `src/test/hermes-session-hooks.test.tsx` | Hooks partagés par la conversation et la future surface Code (lot C0.3) : voir la ligne AgentWorkspace.tsx ci-dessus et le README du module |
| `FORK_NOTES.md`, `HANDOFF.md` | Traçabilité fork + handoffs humains |
| `src/lib/chat-blocks.ts`, `src/components/chat-blocks/ChatBlockView.tsx`, `src-tauri/src/open_url.rs`, `docs/adr/0024-chat-blocks-are-in-band-fenced-json.md` | Protocole des blocs de chat (parse/validation sans dépendance, caps + https-only + domaines dérivés), composants carte/squelette partagés desktop+mobile, commande d'ouverture https (navigateur desktop / `UIApplication openURL:` iOS) |
| `src/lib/destinations.ts`, `src-tauri/src/destinations.rs` | Vocabulaire des destinations (`subrosa://note/<id>`, `chat[/<id>][?q=]`, `dictation`, `studio`, `record`) : parseur strict côté shell, constructeur côté Rust, un test par côté |
| `src-tauri/src/calendar.rs`, `src/lib/calendar-link.ts`, `src/components/calendar/MeetingContext.tsx`, `docs/adr/0025-the-calendar-is-context-on-a-note.md` | Pont EventKit (les 2 plateformes), règle de rattachement + permission au bon moment côté shell, les 2 seules surfaces d'agenda de l'app (ligne sous le titre, question d'ambiguïté avec « Neither » comme vraie réponse) |
| `src-tauri/src/moments.rs`, `src-tauri/migrations/013_briefs.sql`, `src/lib/note-speech.ts`, `src/components/note-editor/ListenButton.tsx`, `src/components/settings/MomentsSettingsSection.tsx` | Le brief et le récap (règles pures testées : qualification, sentinel NOTHING, première phrase du récap), la table durable, le texte prononçable d'une note et son bouton, le réglage des deux moments |
| `src-tauri/src/actions.rs`, `src-tauri/migrations/014_agent_actions.sql`, `src/components/chat-blocks/ProposalCard.tsx` | Le registre d'actions proposées, la table qui porte l'état « fait » hors du message immuable, et la carte qui la lit |
| `src-tauri/src/spotlight.rs`, `src/lib/automations.ts`, `src/components/settings/AutomationsSection.tsx` | L'index système (règle de vie privée pure et testée : le corps n'atteint jamais l'index sans consentement) et les adresses d'automatisation partagées par les 2 shells |
| `june-api/crates/{providers/src/osm_places.rs, services/src/places.rs}`, `src-tauri/src/map_render.rs`, `src/lib/map-projection.ts`, `src/components/chat-blocks/PlacesCard.tsx` | Verticale lieux : provider Nominatim (mapping wire testé), service, compositeur de carte statique (projection miroir de map-projection.ts — les deux doivent rester d'accord ou les épingles dérivent), fitBounds/pixelOffset, carte lieux (épingles DOM synchronisées survol⇄liste, attribution obligatoire, dégradé liste seule sans carte) |
| `june-api/crates/providers/src/google_places.rs`, `src-tauri/src/places.rs`, `src/components/settings/PlacesSettingsSection.tsx` | Provider Google Places API (New) (searchText + FieldMask minimal facturé, mapping wire testé, 1ʳᵉ photo seulement), module clé+photos app (keychain `.places`, `SUBROSA_DEV_PLACES_KEY` en debug, validation stricte des photo refs), section réglages desktop |
| `src-tauri/src/carpe_diem/{mod,branding,settings,sidecar}.rs` | Branding Rust + store réglages/keyring + IPC + **gestionnaire de sidecar june-api** |
| `src/lib/branding.ts` | Constantes de marque + défauts Carpe Diem (frontend) |
| `src/lib/carpe-diem-credits.ts` | Hook `useCarpeDiemCredits` (solde + facteur de prix pour le footer sidebar ; poll 60 s + refresh au focus). **Rail-aware (2026-07-15)** : `carpe_diem_get_credits` (settings.rs) renvoie le solde du **rail ACTIF** (pas toujours le pool credits) — si `effective_rail`=prepaid, `availableCredits` = `usdcBalance × 100` du compte prepaid + champ `rail` ; footer (`creditsLabel`) et écran Réglages mobile étiquettent « · prepaid ». Sinon le footer mentait (pool credits affiché pendant qu'un rail prepaid vide 402-ait). **Proposition proactive (2026-07-15)** : `carpe_diem_get_credits` renvoie aussi `suggestSwitchTo` (`suggest_switch` : rail actif < 0,01 $ ET l'autre rail a des fonds → l'autre rail), et `components/carpe-diem/RailSwitchBanner.tsx` (partagé, monté dans `App.tsx` main-panel + `MobileApp` shell) affiche une bannière « ton X est vide, bascule sur Y ? » avec un bouton one-click `carpe_diem_set_rail` — dismissible par suggestion, pas de poll en plus (réutilise `useCarpeDiemCredits`). |
| `src/components/settings/CarpeDiemSettings.tsx` + `src-tauri/src/carpe_diem/settings.rs` + `src/lib/carpe-diem-billing.ts` (**panneau Paiement rail-aware**, 2026-07-15) | Section Réglages (base URL + clé + test + statut sidecar) **+ panneau « Payment »** : CD facture **un rail à la fois** — un **compte prepaid** (USDC auto-custodial) et un **pool credits** sont des soldes séparés, et le rail actif (`auto` route vers le prepaid si un compte existe) peut être **vide pendant que l'autre a des fonds** → 402 « Payment rail cannot cover » que « recharge » ne corrige pas (incident « Rosa - Spot »). Commandes Rust `carpe_diem_get_billing` (agrège `/v1/credits` + `/v1/prepaid/status` + `/v1/prepaid/rail`, cdm_ only, best-effort) et `carpe_diem_set_rail` (`POST /v1/prepaid/rail`) — **dans les DEUX `generate_handler!`** (carpe_diem partagé). `deriveBilling` (lib) calcule le rail effectif + l'alerte « rail actif vide / fonds ailleurs ». UI : 2 soldes distincts + rail actif + bascule (auto/credits/prepaid) + bandeau d'alerte ; réutilisé compact sur mobile (`SettingsScreen`). Messages 402 runtime (`june_api.rs`, `agent_lite/mod.rs`) reformulés pour pointer le panneau Paiement (substring « balance is too low » gardé pour `isInsufficientCreditsMessage`). |
| `src-tauri/src/db/{migrations,repositories}.rs`, `src-tauri/src/{domain/types,commands,lib}.rs`, `src/lib/tauri.ts`, `src/lib/vision-routing.ts` (nouveau), `src/components/mobile/{ModelSheet.tsx, screens/AgentScreen.tsx}`, `src/app/mobile/MobileApp.tsx`, `src/components/agent/AgentWorkspace.tsx`, `src/styles/mobile.css` (**Changer de modèle en cours de conversation**, 2026-07-17, [ADR-0013](docs/adr/0013-mid-conversation-model-switching.md)) | Le modèle devient une **propriété du tour**, pas de la session (voir ADR-0013 : on n'utilise **pas** le rebind `/model` Hermes, invérifiable). **(1) Modèle persistant par session** : colonne `agent_tasks.model` (via `ensure_column`), `create_agent_task(model)` + `set_agent_task_model` (commande partagée, **2 `generate_handler!`**), le picker mobile restaure `task.model` à l'ouverture et persiste les switches. **(2) Resend** : mobile ne perd plus le message (retry re-joue le tour sans retaper, sur le modèle courant ; composer restauré si la création du task échoue) ; desktop pose un « Try again » sur `UpstreamBusyNoticePart` (prop `onRetry` de `AgentChatTurnRow`, re-soumet le dernier message user). **(3) Fork** : `fork_agent_task` (repo + commande partagée) copie le transcript sur un modèle choisi, l'original intact ; UI = bouton branch par ligne du `ModelSheet` (`onFork` optionnel) → nouveau thread via `openChatSession` (prop `onOpenSession` d'`AgentSessionScreen`, câblée dans MobileApp). **(4) Vision auto-route** : `resolveTurnModel` (lib pure) route un tour image vers un modèle vision-capable indépendamment du modèle de chat, appliqué dans `send()`/`retryTurn()`. Tests : `agent.rs` (model+fork repo), `tauri-contract`, `mobile-chat-model`, `agent-workspace` (busy retry), `vision-routing`. | Réappliquer : `ensure_column` model + `fork_agent_task`/`set_agent_task_model` (repo+DTO+**2 listes**), binding tauri, `onRetry` d'`AgentChatTurnRow`, `onFork`/`onFork` du ModelSheet, `onOpenSession` MobileApp, `resolveTurnModel` + son câblage ; garder l'ADR-0013 |
| `src/components/carpe-diem/CarpeDiemGate.tsx` | Écran de connexion premier lancement |
| `src/test/carpe-diem-settings.test.tsx` | Tests UI Carpe Diem |
| `src-tauri/src/carpe_diem/cache_stats.rs`, `src/lib/carpe-diem-cache.ts`, `src/test/carpe-diem-cache.test.tsx` (**Ledger de cache**, 2026-08-21) | Agrégat **en mémoire, par lancement** de ce que le cache de prompt de l'operator a fait : alimenté depuis `proxy_agent_chat_completions` (le seul point que traversent les deux coques — agent desktop, agent-lite, extraction mémoire, titres de session, briefs Studio), lu par la commande `carpe_diem_cache_stats` (**dans les DEUX `generate_handler!`**, avec un test qui le vérifie en lisant `lib.rs`). Rendu par `SessionUsagePanel` (2e source à côté de celle du gateway Hermes, qui ne peut pas connaître le cache) et par la carte « Prompt cache » de `CarpeDiemSettings` (donc aussi sur mobile). Pas de table : la question est « est-ce que le cache marche là maintenant », pas un historique. |
| `june-api/crates/providers/src/agent_chat_stream.rs`, `src-tauri/src/carpe_diem/stream_usage.rs`, `src-tauri/src/sse_lines.rs`, `src-tauri/src/stream_relay.rs`, `src/lib/agent-lite-delta.ts`, `docs/adr/0063-the-sidecar-streams-agent-chat.md` (**chat agent streamé**, 2026-09-25) | Relais SSE du sidecar avec scanner d'usage borné (côté june-api, fichier ajouté pour ne pas grossir `venice.rs`) ; lecture de l'usage dans la dernière frame côté shell quand les en-têtes `x-june-*` manquent ; découpe SSE sur les octets partagée par agent-lite, ask et note_ai. Voir l'entrée ADR-0063 des fichiers upstream modifiés. |
| `src-tauri/src/carpe_diem/media.rs` | **Proxy média Studio** : commande générique allowlistée vers `/image/*`, `/video/*`, `/audio/*`, `/chat/completions` (clé lue du keychain, jamais exposée à la webview) ; catalogue fusionné CD `/v1/models` + contraintes du catalogue public Venice (ids identiques) + `/pricing` ; galerie d'artefacts sur disque (`$APPDATA/studio-media/`). Voir `docs/adr/0008-studio-media-proxy-in-tauri.md` |
| `src/lib/studio/seedance.ts` (2026-08-14) | **Contrat seedance** (guide Venice Seedance 2.0) : caps par version (refs images 9 en 2.0 / 30 en 2.5, clips 3/10, durée combinée 15s/30s), **mentions canoniques** `<Image 1>`/`<Video 1>`/`<Audio 1>` (`referenceMention`, prose ailleurs), les 4 workflows routés par le prompt (`SEEDANCE_WORKFLOWS`, `detectSeedanceWorkflow`) + garde-fou anti-misrouting (`seedancePromptAdvice`, branché sous le prompt des deux shells), validation locale des photos (≥300px, ratio hors 0,4-2,5), caveat des modèles publics `-basic` (refus des personnes malgré l'attestation), plafond 35 MB de requête. `video-request.ts` gagne `reference_video_urls`/`reference_audio_urls`/`reference_video_total_duration` (audio jamais seul), `model-constraints.ts` gagne l'entrée seedance-2-5 (4-30s, 480p/720p) et le ratio `adaptive` sur les variantes reference (en dernier : ne doit pas devenir le défaut) |
| `src/lib/studio/{seedance,reference-media,catalog,video-request}.ts` + `src/components/{studio/VideoStudio.tsx, mobile/{ModelSheet.tsx, screens/StudioScreen.tsx}}` + `src/lib/artifact-media.ts` (**Médias de référence : découvrabilité, gating, parité**, 2026-08-14, [ADR-0022](docs/adr/0022-model-inputs-follow-published-constraints.md)) | Parti de « je ne vois pas seedance 2.5 R2V sur mobile » — le modèle était atteignable mais invisible, et deux vrais bugs derrière. **(1) Découvrabilité** : une famille vidéo = 1 ligne pour jusqu'à 4 modèles, donc chercher « r2v » / « rtv » / `seedance-2-5` ne matchait rien ; `videoFamilySearchTerms` (ids + noms des variantes + raccourcis de direction) alimente `ModelSheetEntry.keywords`, et `variantHint(family, model)` nomme la variante résolue (« reference to video · Seedance 2.5 R2V ») sur les **deux** shells. **(2) Gating par contraintes publiées (ADR-0022)** : `supportsReferenceMedia` (id-only) → `takesReferenceClips`/`takesReferenceAudio` qui lisent `constraints.video_input`/`audio_input`, le repli id ne s'appliquant qu'en l'absence de flag (et connaissant le tier `-basic`) ; le desktop n'offre donc plus de slot clips sur les variantes qui les refusent (dépense inutile), `maxReferenceAudio` est un cap séparé, `seedanceWorkflowsFor` retire les 3 ouvertures clip-driven aux modèles sans video input, et les clips/audio déjà choisis sont purgés au changement de famille. **(3) Parité mobile** : `MediaReferencePicker` (clips + audio, liste numérotée, `accept=video/*|audio/*`, galerie) — mesure via **object URL** (WKWebView ne charge pas un `data:` dans un `<video>`), envoi via `artifactDataUri` (jamais un blob dans un body) ; boutons de workflow des deux côtés (dont la recette `reference`, qui manquait aussi au desktop). **(4) Garde-fous** : `reference-media.ts` partagé (`referenceClipProblem`, `referenceAudioProblem`, `referenceFileTooBig` avant lecture, `mediaSeconds` borné), `seedanceImageProblem` sur mobile, et `inlineMediaInputs(body)` + `requestSizeProblem` qui plafonnent le **corps entier** avant l'envoi (les deux shells). **(5) Attestation** : un clip montre une personne comme une photo → `needsSeedanceConsent(model, hasFaceMedia)` et `videoRequestBody` incluent les clips. **(6) Catalogue** : `videoFamilyKey` découpe la direction **au milieu** de l'id en gardant `-basic` (les deux tiers ne doivent pas fusionner), et `familyDisplayName` rend lisibles les familles que Venice ne nomme pas (`seedance-2-0` → « Seedance 2.0 (full) »), le tag de tier n'apparaissant que si les deux tiers existent. Tests : `studio-seedance-catalog` (fixture capturée du catalogue live, 22 ids), `studio-seedance-discovery`, `studio-reference-media`, + ajouts dans `studio-catalog`/`studio-seedance`/`studio-video-request`/`studio-workflow-validator`. | Réappliquer : les 3 nouveaux fichiers (`reference-media.ts`, la fixture, les 2 suites), `keywords` dans `ModelSheet`, `variantHint`/`videoFamilySearchTerms`/`humanizeModelId` dans `catalog.ts`, `inlineMediaInputs` dans `video-request.ts`, `artifactDataUri` dans `artifact-media.ts` ; garder l'ADR-0022 |
| `src/lib/studio/{types,client,catalog,paths,async-job,artifacts}.ts` | Lib Studio frontend : client IPC typé (retry/backoff), catalogue + groupement familles vidéo t2v/i2v + matrice lyrics musique + estimation de coûts, chemins par backend (musique = `/audio/music/*` sur CD ; retrieve superset `{id, queue_id, model}`), jobs async persistés (reprise après restart), galerie |
| `src/lib/studio/workflow/{schema,validator,engine,cost,models,store,templates,index}.ts` + `src/lib/studio/workflow-run.ts` | Workflows média : schéma déclaratif de nodes (textInput/asset/document/chat/image/**imageEdit** (composeImages 1-3 sources, modèles via `imageEditModels` incl. passthroughs CD)/tts/music/video/lastFrame/gate/assemble/output) à **ports d'entrée nommés** (un node vidéo distingue prompt / opening frame / end frame / références ; ports média contraignants, résolution par affinité de kind pour les edges sans port — rétro-compat), validateur (cycles DFS, kinds par port, capacités, ports requis, params requis), engine par niveaux topologiques avec outputs typés et **persistance à la production** via un `WorkflowStorage` injecté (chaque média sauvé au node qui l'a produit, avec modèle/prompt réels et **liens parent ADR-0019** quand un plan continue un autre via lastFrame — les chaînes produites par workflow sont de vraies chaînes galerie), node assemble (cut list en ordre de connexion, trims automatiques aux handoffs, piste audio optionnelle → un film dans la galerie), **node gate** (pause d'approbation : statut `awaiting` + statut de run `awaiting_gate`, passthrough du candidat choisi — les prises alternatives sont des nodes séparés branchés sur un même gate, l'approbation choisit ; approbations par run, jamais stockées dans le workflow — addendum ADR-0021), **modèle de coût** (`cost.ts` : estimation par node via la même machinerie que le reste du Studio — costCredits plats, paliers musique × priceMultiplier, `/video/quote` USD→crédits au lancement — total sur la toolbar, handshake de confirmation pré-dépense au-delà de 20 crédits / vidéo quotable / média non pricé, coûts estampillés sur les artefacts produits donc `chainCost` juste), persistance SQLite (`studio_workflows`, migration 040, ADR-0075), templates (dont « Short film with score »). **Découpage 2026-10-17** : `engine.ts` ne garde que l'ordonnanceur ; le code par type de nœud est dans `execute-node.ts`, le gate dans `gate.ts`, la patience d'interruption dans `transient.ts`, les types dans `run-types.ts` ; le drapeau `paid` du schéma (`isPaidNode`) décide du contrôle de budget, et `workflow/spend.ts` (`spendGuard`) est le garde partagé par le canevas (nœuds à l'usage admis tant que le solde dépasse la réserve) et les productions (`productionBudget`, refus de tout nœud non chiffré). **Format v2** (`WORKFLOW_FILE_VERSION = 2`) : le graphe stocké garde ce que cette version ne lit pas (`Workflow.extra`, rendu tel quel à chaque sauvegarde et à l'export), un nœud porte sa version de schéma `v`, `workflow/migrate.ts` (renommages et remodelages de réglages, à l'ouverture et à l'import seulement, jamais sur un lancement gelé) ; une ligne d'un format plus récent s'ouvre en lecture seule (`readOnly`, jamais sauvegardée par-dessus). **Fiabilité des rendus** ([ADR-0114](docs/adr/0114-a-refused-render-is-queued-again-and-a-settling-one-is-heard.md)) : `workflow/render-wait.ts` attend un rendu sur l'événement `june://media-job` (+ relecture au retour au premier plan et toutes les 30 s), `withSubmissionSlot` limite à 2 les POST payants simultanés (tous lancements confondus), et un 429/402 à la soumission (refus définitif, `details.status`/`retryAfterMs` renvoyés par `media_job_queue`, sans notification) est resoumis sous un nouvel id après le `Retry-After`. **Cache des étapes** ([ADR-0115](docs/adr/0115-an-unchanged-step-is-reused-never-bought-twice.md), migration 079, `carpe_diem/workflow_cache.rs`, 4 commandes dans les deux listes) : `workflow/signature.ts` (clés statique et d'exécution), option `cache` du lanceur passée par le canevas seul (`workflowStepCache`), `useReusePrediction` + `withReusedSteps` pour le prix, badge « Réutilisé »/« Gratuit », bouton « En refaire un » (compteur `take`), interrupteur `freshEachRun` ; `findArtifact` mémorise la liste de la galerie 10 s. **Historique** (`carpe_diem/workflow_history.rs` : `workflow_run_history` sans les graphes gelés, `workflow_run_prune` garde les 30 derniers lancements terminés du workflow, jamais ceux d'une production) : à l'ouverture, les nœuds montrent les sorties du dernier lancement (`runResults`), panneau `RunHistoryPanel` (afficher les résultats, restaurer le graphe gelé). **Ordonnancement** (addendum ADR-0114) : `runWorkflow` a deux ordonnanceurs, `levels` (défaut, productions) et `ready` (canevas, avec `isolateFailures`) ; `workflow/partial.ts` (`pruneToTargets`) pour « Lancer cette étape » (graphe élagué gelé comme définition) ; `ValidationIssue` porte `port` et `code`, les erreurs s'affichent sur le nœud (`data-invalid`) et la liste du haut localise l'étape. **Modes** (`workflow/modes.ts`, `WorkflowNode.mode`) : « Sautée » (`bypass`, passe son entrée du même genre) et « Désactivée » (`mute`, retire aussi ce qui ne peut plus tourner sans elle), résolus par `applyModes` avant validation, prix, prédiction et lancement ; l'import Comfy traduit les modes 4 et 2 au lieu de les écarter (addendum ADR-0075). **Prix en direct** : `useLiveQuotes` (devis `/video/quote` à l'édition, une tentative via `mediaJsonOnce`, un à la fois, mémorisé par réglages), badge par nœud (`data.price`, « à l'usage » pour les mesurés), survol de Lancer = étapes qui vont payer surlignées, plafond de dépense saisi dans le dialogue (`spend-ceiling.ts`, localStorage) et appliqué par `spendGuard`. **Édition du canevas** (`useCanvasEditing`) : annuler/rétablir (`workflow/history.ts`, 50 pas, boutons et ⌘Z/⇧⌘Z), copier/couper/coller par les événements DOM du presse-papiers (le menu Édition natif possède ces raccourcis), ⇧ pour coller avec les connexions entrantes (`workflow/clipboard.ts`), ⌘D, ⌘A, F, ⌘↵ ; actions offertes à la palette ⌘K via `lib/contextual-commands.ts` (groupe « Sur cet écran » de `Sidebar.tsx`). **Recherche d'étapes** (`workflow/node-search.ts`, `NodeSearch`) : double-clic sur le canevas (`onPaneClick`, `detail === 2`) ou `/`, score flou maison, groupes par usage ; relâcher un lien dans le vide ouvre la recherche filtrée (correspondances idéales seulement) et branche l'étape choisie ; lâcher sur le corps d'un nœud colle au port compatible. **Sélection et arêtes** : `SelectionToolbar` (`NodeToolbar` de React Flow : lancer la sélection, ignorer/désactiver, dupliquer, aligner, répartir, supprimer ; `workflow/arrange.ts`), arêtes colorées par genre (tokens `--kind-text/image/video/audio`), animées seulement vers une étape en cours, bouton de suppression sur une arête sélectionnée, reconnexion (`reconnectEdge`), Maj = grille 16 px, minicarte colorée par statut. **Mise en page** : « Ranger » (`layered` dans `arrange.ts`, colonnes par plus longue chaîne d'entrées, curseur d'écart appliqué en direct, « Remettre en place »), nœud compact sous le zoom 0,5 (`minZoom` 0,15), nœuds repliables/épinglables/teintés (`collapsed`, `pinned`, `color` sur `WorkflowNode`, hors signature ; tokens `--tint-*`), nœud `relay` résolu comme une étape ignorée par `applyModes` ; la barre de sélection passe sous la sélection quand il n'y a pas la place au-dessus. **Cadres et notes** (addendum ADR-0075) : `Workflow.frames` (`workflow/frames.ts` : `frameAround`, `stepsInFrame` par le centre, `cleanFrames`), gardés par le store, le fichier exporté et l'historique d'annulation ; rendus comme nœuds React Flow `frame` (`FrameNode.tsx`, `useFrames.ts`) derrière les étapes (`zIndex` -1, `elevateNodesOnSelect` coupé), déplacés par leur titre en emportant les étapes qu'ils contenaient au début du glisser, redimensionnables, teintables, « contourner les étapes du cadre » ; ⌘G et la barre de sélection encadrent la sélection. Nœud `note` (texte pour le lecteur, retiré par `applyModes`, jamais lancé). L'export garde aussi `mode`, `collapsed`, `pinned` et `color` des nœuds (ils étaient perdus). `serialized` est stabilisé par son contenu (`stableJson`) : sans cela l'effet qui rafraîchit les données des nœuds (prix, problèmes, réutilisation) se relançait sans fin. **Blocs** ([ADR-0116](docs/adr/0116-a-block-runs-as-its-steps.md)) : `Workflow.blocks` (définitions), étape `block` (`params.blockId`, `params.settings`), `workflow/blocks.ts` (ports, création depuis la sélection ⇧⌘E, dégroupage, `cleanBlocks`), `workflow/flatten.ts` (aplatissement avant validation, prix, cache et lancement ; ids `instance/interne` ; graphe écrit gelé dans `extra.written`), `workflow/lift.ts` (statut, prix, réutilisation et problèmes remontés sur l'étape bloc), `sourcePort` sur les arêtes (interface seulement), `BlockStep.tsx` ; dérivés regroupés dans `useRunPicture.ts`, synchro des données de nœud dans `useNodeDataSync.ts`, règle de connexion `canConnect` dans `flow.ts` ; le presse-papiers emporte les définitions. **Édition d'un bloc de l'intérieur** (addendum ADR-0116) : « Ouvrir le bloc » (`useBlockScope` : niveau = chemin d'instances, `composeRoot`/`withLevel` réécrivent le niveau dans son bloc, la sauvegarde porte toujours sur le workflow entier), fil d'Ariane (`BlockBreadcrumb`), face du bloc (`BlockPanel` : nom, entrées, sorties, réglages affichés ; `replaceBlock` retire les fils des ports supprimés sur toutes les instances), `lift.ts` en vues par niveau (`viewAt`) ; le presse-papiers travaille sur le niveau affiché (`canvasGraph`). **Blocs de la bibliothèque** (addendum ADR-0116) : ligne `studio_workflows` d'origine `block` (acceptée par `studio_workflows.rs`), `listWorkflows` les exclut et `listLibraryBlocks` les liste, `library-blocks.ts` (`blockToLibrary`, `blocksForLibraryBlock` : copie par valeur avec `source`), section « Vos blocs » de la bibliothèque, catégorie « Blocs » de la recherche d'étapes (`hitKey`, jamais pour finir un lien). **Nœuds de finition** : `upscale` (`/image/upscale`, ×2 ou ×4) et `cutout` (`/image/background-remove`, Venice seulement : sur Carpe Diem l'étape dit qu'elle n'est pas disponible), payants et chiffrés « à l'usage » ; `soundMix` (voix, effets et musique en une piste : `mixSounds` dans `assemble.ts`, le même mixage hors-ligne que le film, `wav.ts` pour l'écrire, rangé en musique dans la galerie) ; `compare` (avant/après avec curseur, `CompareView`, jamais lancé comme une note : `SHOWN_ONLY` dans `modes.ts`) ; `zoneEdit` (retouche d'un rectangle, réglage `zone` en fractions via `ZonePicker` et `zone-param.ts`, crop envoyé au format accepté par le modèle et fusion native dans le fichier galerie de la source : `composite` ajouté à `DurableRenderRequest`, `fileName` à `LoadedAsset`) ; `sheet` (planche 3×3 d'une seule édition carrée, packs `sheetable` seulement : personnage, expressions). **Blocs livrés** (`block-templates.ts`, 8 : animer une image, meilleur prompt, deux plans enchaînés, voix sur musique, planche de personnage, détourage net, agrandir pour l'impression, corriger une zone) : rangés comme des blocs de bibliothèque (`builtin-block-*`, jamais dans le store), proposés par la recherche via `offeredBlocks`/`findOfferedBlock` ; un test vérifie que chacun, alimenté, passe la validation une fois aplati et ne promeut que des réglages réels. **Nœuds logiques** : `textTemplate` ({{1}}, {{2}}…), `preview` (montre la sortie de sa source, jamais lancé : `SHOWN_ONLY`), `switch` (`switches.ts` : côté fixé résolu dans `applyModes` avec ce qu'il était seul à nourrir ; côté décidé par la condition retenu par `runReady` jusqu'à la décision, l'autre laissé avec une note ; le devis compte le côté le plus cher via `alternatives` ; addendum ADR-0114) ; **réglage pris d'une connexion** (`params.fedParams`, port `param:<nom>` ajouté par `openInputPorts`, `withFedParams` au début de `executeNode`, liste fermée chiffrée au plus cher ; jamais le modèle, un prompt ou une option dont dépend le devis). **Listes** ([ADR-0117](docs/adr/0117-a-list-runs-what-it-feeds-once-per-item.md)) : `textList`, `imageList` (réglage `artifacts`), `splitText` (+ étapes internes `listItem`), `lists.ts` (`expandLists` après `applyModes` dans `useRunPicture`), drapeau `gathers` sur les ports qui prennent une liste entière, `NoItem` et l'issue `unreached` dans le moteur (une ligne absente n'est pas faite, ni ce qui en dépendait ; un port qui rassemble tourne avec ce qui est venu), `items` sur le résultat remonté et grille dans `NodeOutputView`, `lib/keyed.ts` pour des clés stables. **Versions** (migration 081 `studio_workflow_versions`, `carpe_diem/workflow_versions.rs` : 5 commandes dans les deux listes, 100 versions par workflow au plus) : `workflow/versions.ts` (`saveVersion` par `definitionOf`, `versionGraph` par `fromStored`, `graphDiff`/`diffSummary`), `VersionsPanel`, ⌘S et la palette ; revenir garde d'abord l'état courant comme version |
| `src/lib/studio/workflow/open.ts` + `ArtifactOrigin` `surface: "workflow"` (**provenance**, 2026-10-17) | Chaque fichier qu'une étape produit porte `{workflowId, runId, nodeId}` : via le stockage du lancement (`stepStorage` dans `engine.ts`), via le `clientContext` du job durable (accepté par `known_origin` dans `image_refine.rs`) et au sauvetage de `dismissWorkflowRun` ; la visionneuse de la galerie desktop propose « Ouvrir le workflow qui l'a créé » (`OPEN_WORKFLOW_EVENT` → `StudioView` → `WorkflowStudio.pendingWorkflowId`) |
| `src/components/studio/StudioView.tsx`, `studio-keys.ts`, `src/components/sidebar/{Sidebar,SidebarCreateMenu}.tsx` (**onglet Apps**, 2026-10-19, addendum ADR-0111) | Les flux quittent Films pour leur propre onglet « Apps » (six onglets : Image, Vidéo, Audio, Apps, Films, Galerie) ; la place sauvée garde le nom `workflows` ; `requestStudioTab("workflows")` depuis le menu Nouveau (« Nouvelle app ») et la palette ⌘K (« Aller aux apps ») ; la galerie ouvre le flux d'un fichier sur cet onglet ; le canevas prend la pièce entière (`.studio-apps-room`) |
| `src/lib/studio/workflow/embed.ts`, `src-tauri/src/carpe_diem/workflow_embed.rs`, champ `workflow` d'`ExportArtifactRequest` dans `media.rs` (**copie avec son workflow**, 2026-10-17, addendum ADR-0075) | « Enregistrer une copie avec son workflow » dans la visionneuse (image ou vidéo d'origine workflow) : le webview construit le fichier Sub Rosa compact (graphe gelé du lancement via `frozenWorkflow`, sinon le workflow actuel), Rust l'écrit dans la **copie seulement** sous la clé `subrosa-workflow` (PNG `iTXt`, JPEG `COM` ≤ 64 Kio, WebP chunk `SRWF`, MP4/MOV boîte `uuid`), audio refusé. `comfy/embedded.ts` lit cette clé avant celles de ComfyUI (`findSubRosaJson`). L'export simple ne change pas. |
| `src-tauri/src/account/{sync_tables.rs, studio_workflows.rs}`, `src-tauri/src/{workflow_actions.rs, studio_actions.rs, agent_lite/tool_defs.rs, hermes/june_studio_mcp.py}`, `src/lib/studio/workflow/{run-sessions,tabs,app,app-run,template-models,template-price,step-catalog}.ts` + `step-catalog.json`, `comfy/{partners.ts, partner-nodes.json}`, `src/components/studio/workflow/{WorkflowTabs,WorkflowToolbar,WorkflowAppView,AppBuilder,ProposalNotice}.tsx`, `src/components/mobile/screens/studio/{StudioApps,AppRunScreen,AppField}.tsx`, `docs/parity/comfyui.md` (**parité ComfyUI, lots F, 2026-10-17**, ADR-0118 à 0120) | `studio_workflows` dans le registre de synchro en genre `settings` (colonnes de définition seulement ; une ligne reçue vérifiée comme une sauvegarde locale, format plus récent ouvert en lecture seule, rattrapage à l'activation) ; une session de lancement par workflow (`RunSessions`) et des onglets ; 15 gabarits résolus dans le catalogue vivant ; import ComfyUI v2 (sous-graphes → blocs, reroutes → relais, table figée des nœuds partenaires régénérée par `scripts/comfy-partner-map.mjs`) ; mode appli (`Workflow.app`, vue + constructeur) et onglet Apps du Studio téléphone (même `RunSessions`, partagé au niveau du module) ; outil `workflows` de l'assistant (list/read/steps/propose, brouillon d'origine `assistant`, jamais de lancement) ; matrice de parité tenue par `src/test/comfy-parity.test.ts` | Réappliquer tel quel : tout est fork-side. Une sync upstream qui touche `lib.rs` (enregistrement des modules) ou `hermes_bridge.rs` (`/v1/studio/request`) doit garder `workflow_actions` et les quatre actions `workflows.*` ; `step-catalog.json` se régénère avec `pnpm vitest run src/test/workflow-step-catalog.test.ts -u` |
| `src/lib/studio/workflow/templates/` (dossier, remplace `templates.ts`), `template-models.ts`, `comfy/translate.ts`, `video-request.ts`, `catalog.ts` (`takesSourceClip`, `isMotionControlModel`, `takesSpeechTrack`), ports `sourceClip`/`speech` du nœud vidéo dans `schema.ts`, `src/test/fixtures/comfy-corpus/` (**catalogue de gabarits depuis comfy.org**, 2026-10-18, ADR-0121, addenda ADR-0022 et ADR-0119) | 38 gabarits (23 nouveaux) réécrits à partir des recettes officielles de ComfyUI, une liste unique gabarit + genre (`CATALOG`), genres `products` et `brand`, apps groupées par genre sur le téléphone ; un modèle remplaçant doit garder ouverts les ports câblés ; ports vidéo « clip source » (`video_url`, vidéo→vidéo et motion control, sans `duration`) et « parole à suivre » (`audio_url`, Wan 2.5 à 2.7) mesurés sur de vrais rendus ; corpus figé de 49 gabarits Comfy (MIT) qui mesure l'import, `pickModel` par fournisseur et direction | Réappliquer tel quel : tout est fork-side. Après une montée du corpus (`README.md` du dossier), relire le diff de `report.json` ; un nouveau gabarit apporte sa couverture (`src/assets/workflow-covers/<id>.webp`, 640×400) et ses six langues |
| `src/components/studio/*` + `src/styles/studio.css` | Vues Studio : Image (contraintes serveur, variants, edit/upscale, path async pour modèles lourds), Video (quote de prix, poll + chrono, reprise de jobs), Music (règles lyrics par modèle, prix par palier de durée), Workflows (canvas `@xyflow/react`, handles par port nommé, connexions refusées au drop si kind/capacité incompatibles, statut live + % de progression par node, pickers galerie/notes sur les nodes asset/document — `GalleryPicker` multi-kinds + `NotePicker`) ; galerie commune (lightbox, export, suppression). Le canevas vit dans `src/components/studio/workflow/` depuis le découpage du 2026-10-17 (`flow.ts`, `StudioNode`, `StudioEdge`, `ParamField`, `NodeOutputView` qui attend avec le `Veil` de la scène, `RunCostDialog`). Mobile (**retiré le 2026-09-22**, historique) : l'éditeur linéaire offrait aussi asset/document/imageEdit/gate (sheets galerie/notes dans `WorkflowEditor.tsx`), les modèles passent par `modelsForParam` partagé (le mobile ne listait que les modèles t2v pour le step vidéo), et `assembleWorkflow` applique la règle « pending sources » : les steps sans entrée s'accumulent et alimentent tous le prochain step qui accepte des entrées (corrige le textInput en milieu de liste). **Ordre des connexions** (`workflow/ordering.ts`) : l'ordre d'un port multi = l'ordre des edges dans le tableau (contrat verrouillé par tests moteur sur `reference_image_urls`, les sources multi-edit et la cut list) ; UI = badges numérotés côté source (edge custom, masqués sous zoom 0.45), liste réordonnable ↑/↓ sous le port, clic sur une entrée image = insère « image N » dans le prompt, bouton « Order by chain » sur assemble quand le graphe (video→lastFrame→video) contredit l'ordre câblé, candidats du gate numérotés avec « (default) » sur le n° 1 ; côté mobile l'ordre est l'ordre des steps (déjà réordonnable). **Passe d'ergonomie 2026-08-14** (addendum ADR-0022) : (1) **ports pilotés par le modèle** — capacité 0 = port *fermé* (non dessiné, non connectable, erreur nommée du validateur), lu partout via `openInputPorts` et jamais via `schema.inputs` ; la direction vient du catalogue (`videoDirection`) et voyage dans les params (`modelDirection`, écrit par `modelParamPatch`) car ni le validateur ni l'engine n'ont de catalogue ; un id qui n'annonce aucune direction laisse tout ouvert (9 modèles vidéo sur 101, dont 5 i2v) ; l'affinité re-loge sur les ports ouverts mais ne dégrade jamais un média vers un port texte ; `strandedEdges` lâche visiblement les connexions orphelines au changement de modèle **et à l'ouverture** ; (2) **duration / aspect ratio / resolution en listes** (`ParamSchema.modelOptions` + `paramOptions`/`effectiveParamValue`/`paramApplies` dans `workflow/models.ts`) : valeurs de `effectiveVideoConstraints`, affichage = ce qui sera envoyé (miroir du `pick` de `video-request`), re-calage au changement de modèle, réglage inexistant masqué (liste publiée vide ≠ absente, cf. `videoFieldApplies`), et le canvas **apprend des refus** (`rememberConstraintError` sur l'échec d'un node + `explainConstraintError` à l'affichage) ; (3) **nœuds nommables** (`nodeLabel`, nœuds créés sans nom, type en placeholder) ; (4) **vignettes d'asset** (`useArtifactIndex` : un seul `listArtifacts` pour tout l'éditeur ; `useArtifactPreview` : protocole asset sur desktop, image seule sur iOS ; artefact supprimé signalé avant le run) ; (5) **badges d'ordre côté source** + mise en évidence croisée liste ↔ fil ; (6) **bouton « Insert {{input}} »** au curseur, offert seulement là où une entrée texte est câblée (`textSourceLabels`) |
| `src/test/studio-*.test.ts` | Tests catalogue/paths/statuts + validateur + engine (28 tests) |
| `src-tauri/src/memory/{mod,extract,recall}.rs` + `src-tauri/migrations/010_memory.sql` | **Mémoire inter-conversations** : réglages (`memory.json`), commandes CRUD, extraction auto (cadence 3, fenêtre 5+5, importance 1-10 inversée, dédup), bloc d'injection partagé, embeddings BGE-M3 (appel direct Carpe Diem `/embeddings`, blobs f32 LE, backfill best-effort) + recall hybride RRF. Voir `docs/adr/0009-local-cross-conversation-memory.md` |
| `src/lib/memory.ts` | Déclencheur d'extraction desktop (compte les tours assistant par session Hermes, fenêtre les messages, appelle `memory_extract`) |
| `src/components/settings/MemorySettingsSection.tsx` + `src/components/mobile/MemorySettings.tsx` | UI de gestion : toggles (mémoire / apprentissage auto), liste avec pause/édition/suppression, ajout manuel, « forget all » en deux temps |
| `src/test/memory.test.ts`, `src/test/memory-settings-section.test.tsx`, `src-tauri/tests/memory.rs` | Tests : normalisation/fenêtrage frontend, UI Settings, intégration SQLite du repository |
| `src-tauri/src/hermes_working_dir.rs` | **Dossier de travail par session** (ADR-0014) : validation canonique d'un dossier utilisateur avant tout grant sandbox (refus : racines, ancêtres/descendants des stores de secrets, app data dir, préfixes système, containers exacts ; warning « broad ») + commandes `validate_agent_working_dir`/`reveal_agent_working_dir` + tests unitaires (symlinks, espaces/accents) |
| `src/lib/agent-session-working-dir.ts` + `src/test/agent-session-working-dir.test.ts` | Registre localStorage du dossier par session (miroir d'`agent-session-modes.ts` : absence = workspace par défaut) + récents plafonnés + `workingDirDisplayName` |

| `src-tauri/src/{bible,shotlist,timeline,studio_actions}.rs` + `src-tauri/migrations/{017_bible,018_shot_lists}.sql` | **Production de films locale (ADR-0029 à 0033, 2026-08-24)** : la bible (identités persistantes, pointeurs vers des artefacts galerie), la shot list (ligne dérivée sur une note, reprise partie par partie), l'écriture d'un bundle timeline, et la table d'actions partagée par le MCP et agent-lite. Remplace tout le module `videomaker/`, retiré. |
| `src-tauri/src/hermes/june_studio_mcp.py` + `hermes_bridge.rs` (`/v1/studio/request`, `JUNE_SOUL_STUDIO_MD`) | **Surface agent** : deux outils action-discriminés (`bible`, `shots`), ~700 tokens toujours chargés, avec un test qui cliquette la taille. Le détail vit dans le skill `subrosa-production`. Remplace `june_films_mcp.py` et `/v1/films/request`. |
| `src/lib/studio/{timeline/,mix.ts,loudness.ts,judge.ts,bible/}` + `workflow/compile.ts` | **Finition et compilation fork-side** : export FCPXML/xmeml + `.srt`, mix hors-ligne déterministe avec loudness BS.1770 et ducking par automation, juge best-effort, discipline de prompt, et la compilation d'une shot list vers le graphe workflow existant. |
| `src/components/studio/{BibleStudio,ScriptToFilm}.tsx` | Les deux surfaces neuves : nommer une identité une fois, et aller d'une note à un film. Remplacent `FilmStudio`, `FilmDirectorPanel`, `FilmProduceControl` et `VideomakerSettings`, tous supprimés. |
| `.github/workflows/repository-hygiene.yml` (garde `furetier.com\|vmk_\|videomaker`) | Le retrait est **exécutoire**, pas seulement souhaité : une PR qui réintroduit le studio distant échoue, même via un sync amont. Même mécanique que les gardes June d'ADR-0017. |

### Distribution (P5–P8)

**Modifiés en plus :**
| Fichier | Raison |
|---|---|
| `src-tauri/src/updates.rs` | `STABLE_ENDPOINT`/`RC_ENDPOINT` → `Irdanwen/sub-rosa-releases` (Rust possède l'endpoint runtime de l'updater) |
| `scripts/tauri-build.mjs` | Pré-build du sidecar (`build-sidecar.mjs`) avant le bundling ; `SKIP_SIDECAR_BUILD=1` pour la CI |
| `scripts/build-signed-dmg.sh` | Pré-build du sidecar avant le build signé (ce script bypasse tauri-build.mjs) |
| `README.md` | Réécrit pour Sub Rosa (install utilisateur + clé Carpe Diem + dev) + attribution |
| `src-tauri/tauri.conf.json` | (déjà listé) + `externalBin: binaries/june-api`, resource `config.toml`, updater pubkey (nouvelle clé) + endpoint |

**Ajouts :**
| Fichier | Rôle |
|---|---|
| `scripts/build-sidecar.mjs` | Compile `june-api` release par triplet → `src-tauri/binaries/june-api-<triple>` |
| `scripts/build-updater-manifest.py` | Assemble `latest.json` (préfixe les artefacts par plateforme) |
| `.github/workflows/upstream-sync.yml` | PR de sync upstream hebdomadaire |
| `.github/workflows/release.yml` | Build signé multi-OS + publication updater sur `sub-rosa-releases` |

### Décisions produit / findings
- **Sidecar bundling** : `externalBin` embarque `june-api` dans `Contents/MacOS/june-api` ; Tauri le **signe avec l'app**
  (même Developer ID + hardened runtime) automatiquement. Spawn via `std::process` (pas le plugin shell) → **aucune
  capability à ajouter**. `config.toml` bundlé en resource (cwd = resource dir en prod). Vérifié : `Sub Rosa.app` + DMG
  contiennent le sidecar, le binaire embarqué boote contre Carpe Diem, artefacts updater `.app.tar.gz` + `.sig` générés.
- **Seatbelt** : le write-jail de June n'est appliqué **qu'au sous-processus Hermes** (`hermes_bridge.rs`, `sandbox-exec`),
  pas globalement → le sidecar `june-api` tourne sans restriction (le risque #2 du brief est levé).
- **Entitlements** : `com.apple.security.device.audio-input` suffit ; le sidecar (client réseau + listener loopback)
  n'a besoin d'aucun entitlement supplémentaire (June n'est pas App-Sandboxed).
- **Keychain (test)** : un item créé par la CLI `security` n'est pas lisible par un binaire ad-hoc/non signé (ACL) — d'où
  l'escape hatch `SUBROSA_DEV_API_KEY`. En prod, l'app **crée** l'item via l'UI → le relit sans souci (même identité signée).
- **Catalogue de modèles (tâche 12, résolue 2026-07-04)** : `VeniceModelCatalog::priced_models`
  (`june-api/crates/providers/src/venice.rs`) tente d'abord le shape Venice puis retombe sur le shape Carpe Diem
  (OpenAI-flat + discriminant `carpe_diem_type`). Carpe Diem ignore `?type=` (une réponse = tout le catalogue) et ne
  met pas de pricing dans `/v1/models` ; le fallback joint donc `GET {racine opérateur}/pricing` (base_url sans le
  suffixe `/v1`) par id de modèle — prix USD/M tokens pour le texte, **USD/minute audio pour l'ASR** (converti en /s).
  Résultat : ~94 modèles servis (89 text + 5 asr) ; les types image/vidéo/tts/musique/embedding sont ignorés (aucun
  endpoint June ne les consomme). Un modèle sans ligne de pricing est écarté (même règle que le parseur Venice).
  Échec du fetch/parse → dégradation gracieuse inchangée vers les 6 modèles curatés de `config.toml`.
  C'est **le** point chaud du merge upstream dans `venice.rs` (voir tableau des fichiers modifiés).

## Autonomie vis-à-vis de June (2026-07-25)

Le fork ne contacte plus **aucune** infra upstream et ne se présente plus comme June.
Décision + alternatives rejetées : [`docs/adr/0017-product-autonomy-from-june.md`](docs/adr/0017-product-autonomy-from-june.md).

- **Identifiants techniques gardés volontairement** : crate `os-june`, crates `june-*`,
  env `JUNE_*`/`OS_JUNE_LOCAL_DEV*`/`JUNE__*`, événements `june://`, clés `os-june:*`,
  outils MCP `june_*`. Renommer aurait cassé le cherry-pick des correctifs upstream
  (~2000 occurrences, 233 fichiers) pour un gain invisible côté utilisateur.
- **Identité** : `JUNE_SOUL_MD` (`hermes_bridge.rs`) disait « You are June … made by Open
  Software » et récitait les garanties du backend hébergé de June. Réécrit : identité
  Sub Rosa, et les garanties TEE sont attribuées à **Carpe Diem**, pas reprises à notre
  compte. Les fragments `JUNE_SOUL_*` et `JUNE_HINT_*` sont purgés du nom produit ;
  les noms d'outils MCP restent. Épinglé par `sync_june_soul_replaces_default_hermes_identity`.
- **Mot d'éveil dictée** : « hey June » → « hey Rosa » / « hey Sub Rosa »
  (`agent_session_prompt_from_dictation`, le parseur consomme désormais deux mots).
- **OS Accounts supprimé** (voir tableau). Les marques `JuneMark`/`JuneGradientMark`
  vivaient dans `AccountGate.tsx` et sont utilisées par 7 fichiers dont le shell mobile :
  elles ont migré vers `src/components/brand/Marks.tsx` (`BrandMark`/`BrandGradientMark`)
  **avant** la suppression. `SignInStep` portait aussi l'écran de bienvenue → conservé en
  `WelcomeStep` sans les parties compte.
- **Fail-closed** : `june_api_url()` renvoie `Option<String>` et **n'a plus de défaut
  distant** (c'était `june-api.opensoftware.co`, actif à chaque boot avant le spawn du
  sidecar et en permanence si le spawn échouait). Les appelants remontent
  `backend_not_ready` ; `ensure_sidecar_ready()` attend désormais aussi côté desktop.
- **`/verify`** décrit le sidecar local (ce qu'il garde, ce qui sort, ce qu'il ne peut pas
  prouver) au lieu de l'enclave Phala de June. `[attestation]`, `[issue_reports]` et
  `os_accounts.iss` de `config.toml` sont neutralisés — inertes déjà, mais `config.toml`
  est embarqué dans le binaire iOS via `include_str!`.
- **CI** : `rc-desktop-dmg.yml`, `promote-desktop.yml` et `production-desktop-windows.yml`
  supprimés (ils publiaient sur `os-june-releases` avec un token GitHub App scopé sur les
  repos upstream). Addendum daté sur l'ADR 0003. `upstream-sync.yml` gardé.
- **⚠️ Garde CI** : l'étape « Reject reintroduced June coordinates » de
  `repository-hygiene.yml` fait **échouer la PR** si `opensoftware.co`, `os-june-releases`,
  `You are June` ou `made by Open Software` réapparaît hors allowlist. C'est le point le
  plus important de ce lot : sans elle, un cherry-pick réintroduit ces chaînes sans qu'aucun
  test ne bronche. Si une PR de sync échoue là-dessus, **retirer l'apport**, ne pas
  l'adopter ni élargir l'allowlist.

## Portage iOS (2026-07-05)

L'app iPhone partage le frontend React et le core Rust ; Tauri 2 cible iOS via le projet Xcode
généré (`src-tauri/gen/apple/`, committé). Décisions structurantes :

- **Sidecar in-process** : iOS interdit les sous-processus. La composition root de june-api a été
  extraite dans **`june-api/crates/embed/` (`june-embed`)** — `crates/app/src/main.rs` devient un
  CLI mince par-dessus — et `carpe_diem/sidecar.rs` a deux backends (`#[cfg(desktop)]` = spawn du
  binaire inchangé ; `#[cfg(mobile)]` = `june_embed::serve` sur une tâche tokio, shutdown par
  oneshot). Contrat inchangé : mêmes 4 env vars, même `/livez`, mêmes événements de statut.
  `config.toml` est embarqué par `include_str!` (pas de resource path dans le sandbox iOS).
- **Pas de Hermes sur mobile** : l'agent est **agent-lite** (`src-tauri/src/agent_lite/`) — boucle
  d'outils sur `/v1/chat/completions` avec `search_notes` (LIKE sur notes+transcripts locaux,
  `Repositories::search_note_context`) et `web_search` (`/v1/web/search`). Sessions dans les mêmes
  tables `agent_tasks`/`agent_messages`. Desktop garde Hermes.
- **Audio** : cpal enregistre sur iOS, mais il faut configurer/activer `AVAudioSession` avant
  d'ouvrir le stream — `src-tauri/src/audio/ios_session.rs` (objc2, framework AVFAudio lié dans
  build.rs). `UIBackgroundModes: audio` (Info.plist) couvre l'écran verrouillé. Capture système
  et mode `MicrophonePlusSystem` refusés sur mobile.
- **Arrière-plan = lignes durables, pas de tâches longues**
  ([ADR-0018](docs/adr/0018-ios-background-work-is-durable-rows.md)). iOS gèle la WebView et
  suspend le process : rien de long ne peut vivre dans une promesse JS ni dans une tâche tokio
  nue. Toute opération qui peut survivre au premier plan **écrit d'abord une ligne** (`notes`,
  `media_jobs`, `pending_dictations`, `agent_tasks`), et `crate::background::sweep` la relance au
  boot, au `Resumed` et dans les fenêtres BGTaskScheduler. Corollaire : ne jamais rajouter une
  boucle de polling dans `src/lib/studio/` — elle s'arrêterait à l'instant où l'app passe en
  arrière-plan.
- **Deux listes `generate_handler!`** dans `lib.rs` (desktop complète / mobile sous-ensemble) —
  la macro ne cfg-e pas les entrées individuelles. **Garder les commandes partagées en sync.**
- **Shell mobile dédié** : `src/main.tsx` choisit `MobileApp` (`src/app/mobile/`) via
  `isMobilePlatform()` (plugin-os ; override `?mobile=1` en dev navigateur). `App.tsx` desktop
  intact. Le shell réutilise `notesReducer`, les wrappers IPC, `NoteEditor`, `CarpeDiemSettings`.
- **Keychain** : crate `keyring` étendu à `cfg(any(macos, ios))` — validé sur simulateur (probe
  debug au boot, `lib.rs`).

**Fichiers upstream modifiés (iOS) :**
| Fichier(s) | Raison | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | cfg-gating des modules/plugins/setup desktop, split des deux listes de handlers, `#[tauri::mobile_entry_point]`, probe keychain debug | Réappliquer le gating ; toute nouvelle commande partagée va dans **les deux** listes |
| `src-tauri/Cargo.toml` | `crate-type` staticlib/cdylib, plugins desktop sous `cfg(not(ios/android))`, keyring étendu iOS, deps iOS (`june-embed`, objc2), plugins os/clipboard | Garder les blocs target |
| `src-tauri/build.rs` | `rustc-link-lib=framework=AVFAudio` pour iOS | 3 lignes |
| `src-tauri/src/carpe_diem/sidecar.rs` | Backend embedded mobile (voir ci-dessus) | Réappliquer le split |
| `src-tauri/src/audio/capture.rs` | Hooks `ios_session` (configure/deactivate), branche permission iOS | 3 hooks |
| `src-tauri/src/commands.rs` | Rejet `MicrophonePlusSystem` sur mobile, readiness système « unsupported », commande `import_audio_note` | Additif |
| `src-tauri/src/domain/processing.rs` | Tail factorisé `persist_transcript_and_generate` + `process_imported_audio` (m4a/mp3 envoyés entiers au backend) ; langue via `providers::configured_transcription_language` | Réappliquer la factorisation |
| `src-tauri/src/providers/mod.rs` | `configured_transcription_language()` (shim desktop→dictation / mobile→None) | Additif |
| `src-tauri/src/db/repositories.rs` | `search_note_context` + `NoteContextSnippet` (retrieval agent-lite) | Additif |
| `src-tauri/src/june_api.rs` | `extract_chat_completion_text` passé `pub` ; retry transport unique dans `proxy_agent_chat_completions` (verrouillage d'écran iOS : la connexion tombe pendant la suspension, on soigne le sidecar et on rejoue le tour au réveil) | 1 ligne + le bloc retry |
| `june-api/Cargo.toml`, `crates/app/*` | Workspace + CLI mince sur `june-embed` | Réappliquer l'extraction |
| `june-api/crates/config/src/lib.rs` | `load_from_toml_str` + `validate_config` (config programmatique) | Additif |
| `src/main.tsx` | Choix du shell desktop/mobile + import `mobile.css` | 4 lignes |
| `src/app/App.tsx` | `recordingToStatus` extrait vers `src/lib/recording-status.ts` | 1 import |
| `src/components/studio/ImageStudio.tsx` | Logique queue/heavy extraite vers `src/lib/studio/generate-image.ts` | 1 import + 1 appel |
| `src/lib/studio/async-job.ts`, `media-notifications.ts` | Le poll/download/notify est passé côté Rust ; les hooks `useMediaJob`/`useMediaJobQueue` ne font plus qu'observer les lignes `media_jobs` (événement `june://media-job` + réconciliation `media_job_list` au montage) | Ne pas réintroduire un poll JS (ADR-0018) |
| `src/components/studio/{VideoStudio,MusicStudio,SoundFxStudio}.tsx`, `src/components/mobile/screens/StudioScreen.tsx` | Nouvelle signature des hooks (`kind` + `urlFields`, callback qui reçoit un `ArtifactFile` déjà écrit) ; les puces « Resume » ont disparu (Rust poll déjà tout) | Additif |
| `src/lib/tauri.ts` | Wrappers `importAudioNote`, `mobileDictation*`, `agentLiteRun` + types | Additif |
| `vite.config.ts` | `host: TAURI_DEV_HOST \|\| 127.0.0.1` (dev sur device) | 1 ligne |
| `src-tauri/capabilities/*.json` | `platforms` desktop ajoutés (sinon tauri-build iOS rejette `process:allow-restart`) ; permission clipboard | Garder `platforms` |
| `.gitignore` | `src-tauri/gen/` affiné : gen/apple committé, schemas/build ignorés | Garder |

**Ajouts iOS :**
| Fichier | Rôle |
|---|---|
| `june-api/crates/embed/` | Composition root partagée + `serve()` embarquable |
| `src-tauri/gen/apple/` | Projet Xcode (Info.plist : micro, `UIBackgroundModes` audio+processing+fetch, `BGTaskSchedulerPermittedIdentifiers` ; `BackgroundTasks.framework` lié dans `project.yml` **et** dans le `.pbxproj` committé) |
| `src-tauri/tauri.ios.conf.json` | 1 fenêtre, pas d'externalBin/resources/updater |
| `src-tauri/capabilities/mobile-main.json` | Capability du webview mobile (⚠️ `haptics:default` n'existe pas dans tauri-plugin-haptics — lister les `haptics:allow-*` explicites, sinon tous les invokes haptics sont refusés en silence) |
| `src-tauri/src/audio/ios_session.rs` | AVAudioSession (objc2) |
| `src-tauri/src/dictation_mobile.rs` | Dictée in-app (cpal→WAV→`/v1/dictate`+cleanup, historique partagé) |
| `src-tauri/src/agent_lite/mod.rs` | Boucle d'outils agent-lite (tient un `ios_background::BackgroundTask` pendant tout le tour ; `resume_interrupted_turns` rejoue les tours coupés, `TurnClaim` évite la double réponse) |
| `src-tauri/src/ios_background.rs` | Coordinateur d'arrière-plan iOS (objc2) : garde RAII **ref-comptée** sur un seul `beginBackgroundTaskWithName:`, enregistrement + soumission `BGTaskScheduler`, observateurs `didEnterBackground`/`willEnterForeground` ; no-op hors iOS |
| `src-tauri/src/background.rs` | Le sweep durable : notes, jobs média, dictées, tours de chat. Lancé au boot, au `Resumed` et depuis les handlers BGTaskScheduler. `has_pending_work()` décide si on demande une fenêtre à iOS |
| `src-tauri/src/carpe_diem/jobs.rs` | Runner durable des générations Studio (poll + download + notification côté Rust, table `media_jobs`) — la WebView ne fait plus que la mise en file et l'observation |
| `src-tauri/migrations/011_background_jobs.sql` | Tables `media_jobs` + `pending_dictations` |
| `src-tauri/src/carpe_diem/workflow_runs.rs` + `src-tauri/migrations/012_workflow_runs.sql` + `src/lib/studio/workflow-run.ts` (runner durable) | **Runs de workflow durables (ADR-0021)** : tables `workflow_runs`/`workflow_run_nodes` (graphe figé + coûts + état par node), commandes `workflow_run_*` (**2 listes `generate_handler!`**), notification de fin de production ; côté JS le runner crée la ligne avant d'exécuter, persiste chaque transition, route vidéo/musique vers `media_job_start` (`source: "workflow"`, pointeur `pendingJobId` sur la ligne du node), et la reprise réhydrate les sorties (références galerie) + se ré-attache aux jobs en vol ; `media_jobs` gagne la colonne `source` (les hooks Studio ignorent les rows workflow) |
| Sweep `resume_interrupted_processing` (`commands.rs`) | Au `Resumed` et au lancement : re-traite les notes en `failed` (`last_error LIKE '%error sending request%'`) **et** celles restées en `transcribing`/`generating` sans pipeline vivant (`domain::processing::is_processing`) ; s'appuie sur le heal request-side du sidecar |
| `src/lib/mobile.ts`, `src/lib/recording-status.ts`, `src/lib/studio/generate-image.ts` | Détection plateforme + helpers factorisés |
| `src/app/mobile/{MobileApp.tsx,nav.ts}` | Shell mobile (gates, état, navigation tabs+stack) |
| `src/components/mobile/**` | TabBar, StackHeader, écrans Notes/NoteDetail/Folders/Dictation/Agent/Studio/Settings |
| `src/styles/mobile.css` | Chrome mobile (safe areas, 44 pt, tab bar, chat, studio) |

**Résolu (2026-08-13, [ADR-0021](docs/adr/0021-workflow-runs-are-durable-rows-stitched-by-the-webview.md))** :
les runs de workflow sont désormais des lignes durables (`workflow_runs` + une ligne par node,
migration 012) ; les rendus vidéo/musique passent par les `media_jobs` existants (tag
`source = "workflow"`, ignoré par les surfaces Studio), un node en attente enregistre son
job id, et la reprise (bannière sur les deux shells) rejoue les nodes finis depuis leurs
sorties déshydratées et se ré-attache aux rendus en vol — jamais de double achat. La couture
entre rendus reste WebView (lastFrame/assemble exigent WebKit, décision no-ffmpeg) : un run
interrompu reprend au premier plan suivant, exactement le contrat ADR-0018.

## Imports et résumés longs (2026-08-23)

Sub Rosa transforme désormais en note ce qu'il n'a **pas** enregistré : un fichier
déposé, un podcast, une conférence. Trois ADR portent les décisions —
[0026](docs/adr/0026-imported-media-is-decoded-in-process.md) (décodage),
[0027](docs/adr/0027-long-form-summaries-are-a-fork-side-map-reduce-over-turns.md)
(résumé long), [0028](docs/adr/0028-import-links-are-fetched-never-scraped.md)
(ingestion par lien) — et la section « Imports (fork) » de `CONTEXT.md` porte le
vocabulaire. **Aucune ligne n'a été écrite dans `june-api/`** : c'est délibéré
(ADR-0027), et c'est ce qui rend ce lot sans coût de re-merge côté backend.

### Fichiers ajoutés

| Fichier | Rôle |
|---|---|
| `src-tauri/src/audio/decode.rs` | Décodage in-process (Symphonia) d'un conteneur audio/vidéo vers le WAV 16 kHz mono que la transcription veut. En flux : la mémoire dépend du paquet, jamais de la durée. Un fichier vidéo est une piste audio qu'on lit et un conteneur qu'on saute |
| `src-tauri/src/longform/{mod,chunk,prompts}.rs`, `migrations/015_note_summaries.sql` | Le résumé long : découpage sur frontières de tours avec recouvrement, passes map/merge/short vers `/v1/chat/completions` **par le sidecar**, résolution des marqueurs `[t:N]` en horodatages *côté app*, ligne durable reprise partie par partie |
| `src-tauri/src/ingest/{mod,link,feed,fetch,vtt,extractor}.rs`, `migrations/016_ingests.sql` | L'ingestion par lien : classification pure d'une URL, lecture RSS/Atom, téléchargement borné (plafond sur ce qui arrive, pas sur `Content-Length`), lecture des sous-titres publiés, rail extracteur opt-in |
| `src/lib/{import-media,chapters}.ts` | Dépôt d'un fichier par tranches (aucun plafond de taille, sur les 2 shells) ; relecture des chapitres depuis les titres du résumé |
| `src/components/note-editor/NoteSummaryPanel.tsx`, `src/components/notes-list/ImportLinkBar.tsx`, `src/components/settings/ImportSettingsSection.tsx` | L'onglet Summary (invitation chiffrée, progression, chapitres, copie), la barre de lien (prévisualisation hors ligne + téléchargements en cours), le réglage du rail extracteur |
| `src-tauri/tests/{media_decode,shared_commands}.rs`, `src-tauri/tests/fixtures/media/` | 4 tests de décodage sur de vraies fixtures MP3/AAC/H.264 (~35 ko) + **le garde de parité des deux `generate_handler!`** |
| `src/test/{import-media,note-summary-panel,import-link-bar,chapters}.test.ts(x)` | 37 tests front |

### Fichiers upstream modifiés

| Fichier(s) | Raison | Re-merge |
|---|---|---|
| `src-tauri/src/audio/turns.rs` | `normalize_wav_for_transcription` **réécrit en flux** (il chargeait tout l'enregistrement en `Vec<i16>` avant même de décider qu'il n'avait rien à faire) ; ajout de `LinearResampler` (rééchantillonnage incrémental, épinglé contre l'ancien oracle whole-buffer), `TranscriptionWavWriter`, `split_wav_for_transcription_with_limit`, `MAX_IMPORT_CHUNK_MS` | Garder la version fork : elle lève un plafond de durée réel. L'ancien `resample_linear` vit maintenant dans le module de test comme oracle |
| `src-tauri/src/domain/processing.rs` | `process_imported_audio` décode d'abord et ne retombe sur l'envoi du fichier entier que si Symphonia ne sait pas le lire ; `PreparedWavRun`/`transcribe_prepared_wav_and_generate` extraits pour partager le chemin ; `process_captioned_import` (sous-titres au lieu de transcription) ; `persist_generation_for_transcript` extrait ; `is_wav_path` | Réappliquer ; le découpage en helpers est la partie à garder |
| `src-tauri/src/commands.rs` | `IMPORTABLE_AUDIO_EXTENSIONS` élargi (vidéo incluse), `stage_imported_file`/`discard_staged_import` (dépôt par tranches), variante `staged_path`, `import_media_from_path[_with_captions]` extraits, **`retry_processing` route les imports compressés vers `process_imported_audio`** (un réessai les envoyait à un lecteur WAV : cassé depuis toujours) | Le fix de `retry_processing` est un correctif de bug, pas une préférence |
| `src-tauri/src/lib.rs` | 12 commandes dans les **deux** `generate_handler!` (2 desktop-only : le rail extracteur) ; `pub mod {ingest,longform}` ; suppression d'un doublon préexistant `commands::delete_agent_task` | `tests/shared_commands.rs` refuse maintenant toute dérive entre les deux listes |
| `src-tauri/src/background.rs` | Deux entrées de balayage : résumés longs inachevés, téléchargements inachevés | Additif |
| `src-tauri/src/db/repositories.rs` | Méthodes `note_summary*`/`ingest*`, `set_audio_artifact_duration`, et **`search_note_context` couvre les résumés** (sans ça le meilleur contenu de l'app serait le seul que la recherche ne trouve pas) | Additif |
| `src-tauri/src/agent_lite/mod.rs` | Outils `summarize_note` + `import_link` (ils *démarrent* un travail et le disent), `read_note` transmet le résumé long, prompt système étendu | Additif |
| `src-tauri/src/actions.rs`, `src/lib/chat-blocks.ts`, `src/components/chat-blocks/ProposalCard.tsx`, `src-tauri/src/hermes_bridge.rs` | Deux nouvelles actions proposées (`summarize`, `importLink`) : c'est la parité desktop, et c'est le bon garde-fou puisque les deux dépensent de l'argent | Une branche par fichier, comme le dit la doc d'`actions.rs` |
| `src-tauri/src/hermes/june_context_mcp.py` | `get_note` renvoie `longFormSummary` (lecture défensive : la colonne n'existe pas sur une base antérieure) | Additif |
| `src/components/note-editor/NoteEditor.tsx` | 3ᵉ onglet « Summary » (offert seulement s'il y a un transcript), saut de chapitre vers le tour du transcript, `data-turn-id` | Réappliquer |
| `src/components/notes-list/NotesList.tsx`, `src/app/App.tsx`, `src/app/mobile/MobileApp.tsx`, `src/components/mobile/screens/NotesScreen.tsx` | Zone de dépôt + bouton Import + `headerAccessory` (la barre de lien est passée en `ReactNode` : `NotesList` doit rester présentationnel), destination `import`, sélecteur mobile élargi à la vidéo | Réappliquer |
| `src/lib/destinations.ts` | Destination `subrosa://import?url=…`, validée deux fois | Additif |
| `src-tauri/Cargo.toml` | `symphonia` 0.5.5, `quick-xml` 0.39 (déjà transitif), feature `process` de tokio **par cible desktop** | Garder le ciblage : iOS ne doit pas embarquer de machinerie de sous-processus |
| `src/test/setup.ts` | Polyfill `Blob.arrayBuffer` (jsdom ne l'a pas ; tous les moteurs de l'app l'ont depuis 2019) | Additif |
| `THIRD_PARTY_NOTICES.md` | Symphonia (MPL-2.0) | Obligatoire |

### Pièges

- **Opus et HE-AAC ne sont pas décodables** (Symphonia ne les implémente pas), et
  Opus est le codec audio par défaut de YouTube. C'est pour ça que le rail
  extracteur **sélectionne** un flux m4a/mp3 (`-f bestaudio[ext=m4a]/…`) au
  lieu de demander une conversion `-x --audio-format`, qui exigerait un ffmpeg
  que l'app n'embarque pas. Ne pas prétendre le contraire :
  un fichier indécodable retombe sur l'envoi entier, et le dit par son nom.
- **Le modèle ne produit jamais d'horodatage.** Il rend un marqueur `[t:N]`
  qu'on lui a donné, et l'app résout N en `start_ms`. Un marqueur hors plage
  est borné, pas cru.
- **Une reprise ne rachète pas les parties déjà payées** (`parts_json`), et ne
  les réutilise que si `chunk_count` correspond encore — une note
  re-transcrite se découpe autrement.
- **Supprimer la ligne, c'est annuler** : le résumé long comme le
  téléchargement vérifient l'existence de leur ligne entre deux étapes.
- **Aucun téléchargeur n'est embarqué.** Le rail extracteur cherche un
  `yt-dlp` que l'utilisateur a installé, et seulement si le réglage est activé.
- **Le sidecar embarqué n'est reconstruit par aucun flux local.**
  `scripts/build-sidecar.mjs` n'est appelé que par `release.yml` ; `pnpm
  tauri:dev` lance l'app contre le binaire déjà présent dans
  `src-tauri/binaries/` (gitignoré). Un correctif dans `june-api/` peut donc
  être écrit, testé, mergé — et rester **sans effet dans l'app qui tourne**.
  C'est ce qui a fait qu'un modèle gratuit (`stealth-ox-alpha`, `inputPrice: 0`)
  est resté invisible dans le sélecteur desktop bien après le correctif de prix.
  `make sidecar` reconstruit, `make sidecar-check` avertit, et `pnpm tauri:dev`
  lance l'avertissement au démarrage (sans bloquer).
- **`ProposedAction` a besoin de `rename_all_fields`, pas seulement de
  `rename_all`.** Le premier renomme les *variantes*, le second les champs
  qu'elles contiennent. Il manquait, et le type `note` était donc cassé depuis
  le jour de sa livraison : la carte écrit `noteId`, Rust attendait `note_id`,
  et taper la carte échouait à la frontière IPC. `reminder` et `event` n'étaient
  épargnés que parce que tous leurs champs sont des mots simples. Les
  *arguments* de commande, eux, sont convertis par Tauri (`ArgumentCase::Camel`)
  — le piège ne concerne que les corps désérialisés par serde.
- **Une note créée par une tâche de fond n'apparaît pas toute seule.** La liste
  ne se recharge que sur action explicite, d'où le `onCompleted` de
  `ImportLinkBar`. Toute future création de note hors UI a le même besoin.
- **L'extension de partage iOS n'existe pas** : la destination
  `subrosa://import?url=…` est le contrat qu'elle utiliserait, et elle est déjà
  utilisable via Raccourcis. Ajouter la cible demande un second bundle id et un
  second profil dans `ios-release.yml` — chantier Xcode à part.

## Le conseil (2026-08-28)

Plusieurs modèles lisent une demande **en aveugle**, chacun sur une famille de
poids différente, et la présidence (l'app) en tire un **mandat** : des cases
plafonnées dont le centre est une liste de **critères d'acceptation**, chacun
nommant comment il se vérifie. Un seul agent l'exécute. Le conseil relit
ensuite le travail contre ce même mandat et rend un **verdict**, critère par
critère, avec les preuves.

Décision et alternatives rejetées :
[ADR-0034](docs/adr/0034-the-council-issues-a-verifiable-mandate.md).
Vocabulaire : la section « The council (fork) » de [CONTEXT.md](CONTEXT.md).

### Fichiers ajoutés

| Fichier | Rôle |
| --- | --- |
| `src-tauri/migrations/019_council.sql` | `council_mandates`, `council_turns` (unité de reprise), `council_verdicts` (un par tour) |
| `src-tauri/src/council/mod.rs` | racine : plan chiffré, convocation, situation du terrain, commandes, reprise |
| `src-tauri/src/council/seats.rs` | rosters intégrés, `model_family`, attribution un modèle par famille |
| `src-tauri/src/council/prompts.rs` | tous les prompts + `COUNCIL_PROMPT_VERSION` |
| `src-tauri/src/council/mandate.rs` | plafonds, validation, **rendu déterministe** du prompt et de la reprise |
| `src-tauri/src/council/merge.rs` | routage sans appel modèle : intersection des questions, détection de dissensus |
| `src-tauri/src/council/parse.rs` | extraction du premier objet JSON équilibré |
| `src-tauri/src/council/deliberate.rs` | la séance : aveugle → questions → second tour → présidence → objection |
| `src-tauri/src/council/evidence.rs` | ce que le verdict a le droit de lire (diff git, sinon mtime) |
| `src-tauri/src/council/verdict.rs` | trois lentilles, réconciliation mécanique, résumé ; pour une équipe (C7.4), les checks de l'app en troisième source, qui ne font que retirer des « satisfied » |
| `src-tauri/src/council/checks/` | les checks adoptés d'une équipe (lots C7.3/C7.4) : zone d'attente, garde statique (`vet.rs`, corpus `corpus/`), magasin à empreintes hors jail (`store.rs`), étape 0 et contrôle dans le jail avec la ligne de commande de l'app (`exec.rs`), lecture des rapports structurés (`outcome.rs`), liste fermée du harnais (`harness.rs`), siège d'objection (`objection.rs`) ; passe 2 : la sonde de discrimination (`probe.rs`, stubs écrits par l'app, marques tirées à chaque sonde), les dossiers de dépendances prêtés en lecture seule (`deps.rs`), les manipulations du cadre de test lues dans le diff du codeur (`framework.rs`), le rapport pytest par un plugin de l'app sur un canal à jeton, et la mesure exécutée pour de vrai (`run_tests.rs`, `corpus/run/`). Touche aussi `hermes_bridge/headless.rs` (prison des checks : réseau de C4.1, arbre en lecture seule ; prison de la CLI : dépendances en lecture seule) et `hermes_bridge/sandbox_profile.rs` (`dependency_folders_read_only`, aussi pour le runtime Code de la fenêtre), deux fichiers propres au fork |
| `src/lib/council.ts` | types, bindings, estimation de coût par appel |
| `src/components/agent/council/` | `CouncilSitting`, `MandateEditor`, `VerdictPanel` |
| `src/components/settings/CouncilSettingsSection.tsx` | Réglages › Conseil |
| `src/styles/council.css` | styles (importé par `main.tsx`) |

### Fichiers upstream modifiés

| Fichier | Modification |
| --- | --- |
| `src-tauri/src/lib.rs` | `#[cfg(desktop)] pub mod council` + 13 commandes dans la **seule** liste desktop |
| `src-tauri/src/background.rs` | `council::resume_unfinished` et `council::verdict::resume_unfinished` dans le sweep |
| `src-tauri/src/db/migrations.rs` | enregistrement de `019_council.sql` |
| `src-tauri/src/db/repositories.rs` | bloc `impl Repositories` + 3 mappeurs de ligne |
| `src-tauri/src/domain/types.rs` | DTO du conseil (compilés sur les deux plateformes, pilotés seulement sur desktop) |
| `src-tauri/tests/shared_commands.rs` | préfixe `council::` déclaré platform-specific |
| `src/components/agent/AgentWorkspace.tsx` | `/council`, la séance dans la région principale, le verdict au tour terminal |
| `src/lib/agent-composer-slash-commands.ts` | commande `/council` (**et** la garde `isBuiltinComposerSlashCommandName`) |
| `src/components/settings/AppSettings.tsx`, `src/components/sidebar/Sidebar.tsx` | onglet Conseil dans les **deux** endroits |

### Pièges

- **Desktop uniquement.** Pas de Hermes sur iOS, donc rien à qui remettre un
  mandat. `council::` est déclaré dans `tests/shared_commands.rs` ; c'est le
  seul endroit autorisé à le dire.
- **L'app possède le prompt.** Les sièges remplissent des champs,
  `mandate::render` fabrique la chaîne. Ne jamais demander la chaîne finale à
  un modèle, ni pour le mandat ni pour une reprise (une paraphrase de verdict
  l'adoucit).
- **Un siège parle au plus deux fois.** Une fois en aveugle, puis soit pour
  absorber les réponses de l'utilisateur, soit pour affronter la table, jamais
  les deux. C'est cet invariant qui borne la facture (5 à 9 appels).
- **Le routage ne s'achète pas.** Quelles questions atteignent l'utilisateur et
  qui reprend la parole sont calculés dans `merge.rs`, sans appel modèle.
- **Le verdict ne tourne pas sur les poids de l'auteur** (`session_model` est
  enregistré à la remise, exprès) et **diffe contre `base_commit`**, capturé au
  même moment : sans lui, un travail commité est invisible.
- **Une pause n'est pas une fin.** Le tour terminal propose le verdict ; une
  offre déclinée est mémorisée par tour, sinon chaque pause de l'agent rouvre
  le panneau.
- Ajouter une commande partagée oblige à toucher les **deux**
  `generate_handler!` ; celles-ci sont desktop-only et n'en touchent qu'une.
- **Choisir le modèle d'un siège** : `council/seat_models.rs` (`council.json`,
  miroir en mémoire comme `memory.json`, donc lisible sans `AppHandle` depuis
  `build_roster`). Un choix est **par siège et optionnel** ; les sièges libres
  restent attribués automatiquement. `assign_models` reçoit
  `held_families` pour ne pas redonner une famille qu'un siège épinglé occupe
  déjà. Deux règles survivent à l'utilisateur : un modèle absent du catalogue
  est ignoré (sinon la séance meurt au premier appel), et un juge n'est
  **jamais** mis sur les poids de l'auteur (ADR-0034) — le choix est écarté
  pour cette séance-là, pas supprimé. `reusedByChoice` dit laquelle des deux
  raisons explique un doublon de famille : accuser le catalogue d'un choix de
  l'utilisateur serait faux.
- **`submitHermesSession` rend l'id de session sur le chemin de succès.** Il
  ne le rendait que sur `skipPrompt` (`/image`) ; tout envoi réussi résolvait
  `undefined`. Le seul appelant qui lit cette valeur est la remise du conseil,
  qui en concluait « session could not be started », laissait la séance ouverte
  sur une erreur et **n'appelait jamais `councilBindSession`** — donc le
  verdict n'avait plus rien pour retrouver le travail. Livré cassé en v1.50.0,
  corrigé en v1.52.0. `council-sitting.test.tsx` ne pouvait pas le voir : il
  passe au composant un `onHandOff` mocké qui retourne un id, précisément ce
  qui était faux. Test : `binds the session the mandate was handed to`.
- **Le verdict lit la réponse quand le travail n'a pas touché de fichier.**
  `evidence.rs::from_reply` (kind `reply`) : toutes les demandes ne produisent
  pas de fichiers, et un verdict sans preuve dépensait 3 appels pour écrire
  « unverifiable » une fois par critère. Le transcript vit dans le runtime,
  donc **le shell passe la réponse** (`councilRequestVerdict(id, reply)`,
  prop `readReply` injectée comme le fetcher de `SessionUsagePanel`) et Rust la
  **stocke** (colonne `council_verdicts.reply` via `ensure_column`) — un
  verdict re-piloté après relance doit encore tenir ce qu'il juge (ADR-0018).
  ⚠️ `ensure_column` doit venir **après** les blocs qui créent les tables,
  sinon `run_migrations` panique au lancement. Le dossier de travail reste
  prioritaire : un diff est ce qu'un système de fichiers a observé, la réponse
  est ce que l'agent dit de lui-même — et l'arme `reply` du prompt trace
  explicitement la limite (le texte est le livrable, pas la preuve de ce qu'il
  prétend avoir fait ailleurs).
- **Sans dossier, on ne demande pas l'invérifiable.** `blind_user_message`
  dit aux sièges d'écrire des critères réglables en lisant la réponse. La
  carte de proposition le dit aussi (« No working folder ») **avant** de
  dépenser, et `request` refuse tôt quand il n'y a ni dossier ni réponse.
- **Un siège vide est rejoué une fois** (`completion` → `completion_once`).
  Seule la réponse vide est rejouée : un refus ou un 500 est l'opérateur qui
  parle. Ce n'est pas un siège qui parle deux fois (la borne de l'ADR-0034) —
  un siège qui n'a rien rendu n'a pas parlé. L'appel supplémentaire est
  **annoncé sur la carte** au lieu de gonfler l'estimation.
- **L'objection est visible.** `council_drafts` renvoie aussi
  `PHASE_OBJECTION`, `wasContested()` en dérive, et la vue du mandat dit
  « Nobody attacked this mandate » **là où on décide de le remettre**.
- **Une session ramène à son conseil.** `councilCycleForSession` existait et
  n'était appelé par **aucune** UI ; le bandeau de reprise excluait pourtant
  les séances `executing` au motif qu'« elles sont joignables par leur
  session », ce qui n'était vrai de rien. Un second bandeau, porté par la
  session sélectionnée, ouvre la séance — et `CouncilSitting` affiche
  désormais le mandat **en lecture seule** pour `executing|reviewing|settled`,
  sinon on revenait sur une page sans la seule chose qu'on venait y chercher.
  Le mandat n'est jamais éditable après remise : changer ce contre quoi le
  travail est jugé une fois le travail commencé viderait le verdict de sens.
- **Une séance survit à l'écran qui la portait.** Le mandat est une ligne
  durable, `councilRequest` est un état React : un relancement laissait une
  séance déjà payée (9 appels modèle) vivante en base et injoignable, et
  `/council` n'ouvrait jamais que la suivante. Le workspace cherche donc au
  montage une séance `deliberating|questions|ready` (`isUnfinished`) et
  **propose** de la rouvrir dans un bandeau — jamais ne l'impose : atterrir
  dans un conseil qu'on a quitté exprès est aussi faux que le perdre.
  `/council` sans argument reprend au lieu de gronder. Rouvrir passe le
  `mandateId`, donc lit le cycle existant au lieu de replanifier (et de
  facturer deux fois). ⚠️ Le X **à l'intérieur** de la séance reste un
  `councilForget` : il supprime la ligne, c'est l'annulation ; le X du bandeau
  ne fait que masquer l'offre.
- **La séance met fin au hero.** `detailContent` (donc `CouncilSitting`) n'est
  rendu que dans la branche non-hero d'`AgentWorkspace` ; `heroMode` doit donc
  inclure `!councilRequest`. Sans ça, `/council` sur une session neuve vidait
  le composer et ne changeait rien à l'écran — et un conseil se convoque
  justement avant que le travail commence, donc toujours sur une session
  neuve. Livré cassé en v1.50.0, corrigé en v1.51.0 ; le test de
  non-régression est `puts a new request to the council instead of doing
  nothing` dans `agent-workspace.test.tsx`. `council-sitting.test.tsx` teste
  le composant isolé et ne pouvait pas voir ce trajet.

## L'agent desktop écrit des notes (2026-08-28)

Deux corrections d'un même symptôme : **ce que l'app dit avoir, elle l'a
vraiment**.

**L'agent desktop peut écrire une note.** Son seul outillage local, le MCP
`june_context`, ne savait que lire ; à qui lui demandait « fais-en une note »,
il écrivait un `.md` dans son workspace Hermes et tentait AppleScript vers
Notes.app. Le MCP déclare désormais `create_note` / `append_to_note` et les
fait exécuter **par l'app** via le proxy local (`POST /v1/notes/{create,append}`),
jamais par Python : la base est ouverte `mode=ro` là-bas, exprès. Décision et
alternatives rejetées :
[ADR-0035](docs/adr/0035-the-desktop-agent-writes-notes-through-the-app.md).

**Le panneau Usage ne perd plus ses compteurs.** Hermes garde les compteurs
d'une session en mémoire sur son agent et en reconstruit un à chaque
rechargement : `session.usage` répond alors le modèle et une rangée de zéros
(`tui_gateway/server.py`, `_get_usage`). Le garde-fou existant cherchait un
objet **vide**, que le runtime ne renvoie jamais, donc les zéros passaient pour
une lecture et écrasaient les vrais chiffres.

### Fichiers ajoutés

| Fichier | Rôle |
| --- | --- |
| `src-tauri/src/agent_notes.rs` | le seul endroit où un assistant écrit une note, sur les deux shells : bornes, `create` / `append`, `june://notes-changed` + réindexation Spotlight |
| `docs/adr/0035-…md` | pourquoi l'écriture passe par le proxy et jamais par Python |

### Fichiers upstream modifiés

| Fichier | Modification |
| --- | --- |
| `src-tauri/src/hermes/june_context_mcp.py` | `WRITE_TOOLS` (annoncés seulement avec les coordonnées du proxy) + `create_note` / `append_to_note` qui appellent `call_proxy` |
| `src-tauri/src/hermes_bridge.rs` | routes `/v1/notes/create` et `/v1/notes/append`, `NoteWriteBody`, et le paragraphe « Writing a note » de `JUNE_SOUL_CONTEXT_MD` |
| `src-tauri/src/agent_lite/mod.rs` | les deux outils passent par `crate::agent_notes` (la logique d'append dupliquée est supprimée) |
| `src-tauri/src/lib.rs` | `pub mod agent_notes` |
| `src/lib/hermes-session-usage.ts` | `apiCalls`, `hasAnyReading` refait, mémoire des dernières lectures par session |
| `src/components/agent/SessionUsagePanel.tsx` | repli sur la lecture mémorisée, compteurs inconnus rendus « Unavailable » |
| `src/lib/tauri.ts`, `src/app/mobile/MobileApp.tsx` | `AGENT_LITE_NOTES_CHANGED_EVENT` → `NOTES_CHANGED_EVENT` (`june://notes-changed`) |
| `src/app/App.tsx` | écoute `NOTES_CHANGED_EVENT` et rafraîchit la liste (`refreshNotesList`, jusque-là mort) |

### Pièges

- **Ne jamais écrire dans le SQLite depuis Python.** `connect_readonly` est un
  contrat, pas une commodité. Tout nouvel outil d'écriture suit le chemin de
  l'ADR-0035 : déclaré dans le MCP, routé par le proxy, implémenté une fois en
  Rust.
- **La clé est `noteId`, en camelCase.** `crate::actions` a déjà livré ce bug
  exact une fois. `note_write_reads_the_key_the_mcp_actually_sends` épingle les
  deux côtés ; ne pas le contourner en lisant le JSON champ par champ.
- **Les outils seuls ne suffisent pas.** Sans le paragraphe du SOUL, un modèle
  qui voit un système de fichiers écrit dans le système de fichiers. Le test
  `june_soul_sends_a_written_note_to_the_app_rather_than_the_workspace` garde
  la phrase, y compris le « never write a note the user did not ask for ».
- **Une note écrite est une note**, pas une *meeting note* : celle-ci naît d'un
  enregistrement transcrit. Voir CONTEXT.md.
- **Le compteur qui compte est `calls`.** Un agent frais annonce son modèle
  avec des compteurs à zéro ; ne jamais traiter la présence de `model` comme la
  preuve d'une lecture. Les zéros ne s'affichent pas non plus : un compteur
  inconnu est « Unavailable », pas « 0 ».
- **Les dernières lectures vivent dans un `Map` de module** (`hermes-session-usage.ts`),
  donc elles survivent à un composant et à un test : `forgetReadings()` dans un
  `beforeEach`.
- L'éditeur ouvert sur une note que l'agent complète ne se recharge pas ; seule
  la liste le fait. Connu, non résolu.

## Les rapports deviennent des issues GitHub (2026-08-28)

Le sink upstream vise le tracker os-platform de June via une clé de bot tenue
par le backend hébergé. Ce fork n'a ni backend hébergé ni clé, donc
`june-api/config.toml` laisse la destination vide, le sidecar construit son
`LogIssueReportSink`, et **chaque rapport jamais envoyé est devenu une ligne de
`june-api.log`** pendant que l'app affichait « Your report was sent to the Sub
Rosa team ». C'est la phrase qui était le bug.

Les rapports ouvrent désormais des issues sur `Irdanwen/sub-rosa`, avec une
**identité que l'utilisateur possède** : token GitHub dans le trousseau (l'app
dépose l'issue et rend son URL), sinon le formulaire GitHub pré-rempli dans le
navigateur (l'utilisateur valide). Décision et alternatives rejetées :
[ADR-0036](docs/adr/0036-reports-are-github-issues-filed-with-the-users-own-credential.md).

### Fichiers ajoutés

| Fichier | Rôle |
| --- | --- |
| `src-tauri/src/carpe_diem/issue_reports.rs` | destination : token (trousseau + import depuis le CLI `gh`), découpage `Issue N:`, corps, POST GitHub, URL pré-remplie, `Delivery` |
| `src/lib/issue-report-outcome.ts` | la phrase montrée, dérivée de ce qui s'est réellement passé |
| `src/components/settings/ReportsSettingsSection.tsx` | Réglages › Reports |
| `docs/adr/0036-…md` | pourquoi c'est le token de l'utilisateur et pas une clé embarquée |

### Fichiers upstream modifiés

| Fichier | Modification |
| --- | --- |
| `src-tauri/src/commands.rs` | `submit_issue_report` passe par `carpe_diem::issue_reports::deliver` et renvoie le `Delivery` |
| `src-tauri/src/domain/types.rs` | `SubmitIssueReportResponse.delivery` (optionnel, rétrocompatible) |
| `src-tauri/src/lib.rs` | 5 commandes `issue_reports_*` dans les **deux** listes |
| `src/components/agent/AgentWorkspace.tsx` | la notice vient de `issueReportOutcomeMessage`, plus d'une phrase fixe |
| `src/components/settings/AppSettings.tsx`, `src/components/sidebar/Sidebar.tsx` | onglet Reports dans les **deux** endroits |
| `src/lib/tauri.ts` | `IssueReportDelivery`, `IssueReportSettingsDto`, bindings |

### Pièges

- **Jamais de token dans le binaire.** Le repo source et les builds sont
  publics. C'est la raison d'être de tout le module ; ne pas « simplifier » en
  embarquant une clé de bot, ni en ajoutant un relais (ADR-0017).
- **Le chemin navigateur n'est pas un envoi.** Rien n'existe sur le tracker
  tant que l'utilisateur n'a pas cliqué Submit. `issue-report-outcome.test.ts`
  interdit explicitement le mot « sent » dans cette branche.
- **Un échec avec token ne déclenche pas le navigateur.** Un souci réseau n'est
  pas une raison d'ouvrir une fenêtre à quelqu'un ; ça retombe sur le journal
  local, et l'UI le dit.
- **Les pièces jointes sont nommées, jamais téléversées** : l'API REST GitHub
  ne sait pas attacher un fichier à une issue. Ne pas laisser la copie
  suggérer le contraire.
- **`open_external_url` n'est pas le bon chemin** pour l'URL pré-remplie : il
  plafonne à 2 Ko parce qu'il garde des URL écrites par un modèle. Celle-ci est
  composée par l'app, vers un hôte constant.
- **Le corps navigateur est coupé à ~5 000 caractères** et le dit dans le
  texte. Le chemin token porte le rapport entier.
- **Un en-tête `Issue N:` est un titre**, qu'il y en ait un ou six : le prompt
  le dit explicitement. Un seul en-tête titre l'issue (ne pas « simplifier »
  en `sections.len() < 2` → titre depuis la description : ça jette le titre
  rédigé dans le cas le plus courant). Sans aucun en-tête, la première ligne
  de l'utilisateur fait le titre. Un en-tête sans contenu n'est pas une issue,
  et un en-tête devenu titre ne se répète pas dans le corps.

## Écrire une note, et la faire réécrire (2026-09-01)

L'éditeur de note était un TipTap avec trois boutons, posé sur un convertisseur
markdown de 90 lignes qui **supprimait silencieusement tout ce qu'il ne
connaissait pas au `blur`** : chaque niveau de titre retombait en H1, et les
listes numérotées, imbriquées, les citations, le code, les filets, les liens et
le barré — tous déjà dans le schéma StarterKit — disparaissaient dès que le
curseur quittait l'éditeur. Le bug était invisible parce que la barre ne savait
produire que trois des cinq choses que le convertisseur connaissait.

Trois décisions, trois ADR :
[ADR-0037](docs/adr/0037-the-note-body-round-trips-through-a-document-not-the-dom.md)
(le convertisseur sérialise le **document**, pas le DOM rendu, et il échappe),
[ADR-0038](docs/adr/0038-a-note-rewrite-is-proposed-never-applied.md) (une
réécriture est **proposée**, jamais appliquée), et le vocabulaire dans la
section « Writing a note (fork) » de [CONTEXT.md](CONTEXT.md).

### Fichiers ajoutés

| Fichier | Rôle |
| --- | --- |
| `src/lib/note-markdown.ts` | markdown ⇄ ProseMirror : sérialise le document, échappe à trois niveaux, six normalisations nommées |
| `src/components/note-editor/extensions.ts` | le vocabulaire d'édition en un seul endroit — l'éditeur **et** le test en dérivent leur schéma |
| `src/components/note-editor/SelectionToolbar.tsx` | la barre flottante (titres · listes · marques · lien · IA), forme ancrée sur mobile |
| `src/components/note-editor/blockPalette.ts`, `BlockPaletteList.tsx` | la palette `/` (desktop seulement), sur le popover du composer |
| `src/components/note-editor/useAnchoredPanel.ts` | mesure, calage aux bords, bascule sous la sélection quand il n'y a pas la place au-dessus |
| `src/components/note-editor/RewritePanel.tsx` | la **révision** : ce que le modèle propose, tant que personne n'a cliqué |
| `src/lib/note-rewrite.ts` | le hook qui pilote un run (deltas, annulation, erreurs) et **n'écrit rien** |
| `src-tauri/src/note_ai/` | `mod.rs` + `prompts.rs` : sept réécritures, validation, bornes ; le run lui-même passe par `rewrite_stream.rs` |
| `src-tauri/src/rewrite_stream.rs` | (2026-09-29) le run partagé par `note_ai` et `studio_ai` : registre `Notify` par id, streaming, annulation, réponse vide = erreur, clôture ``` retirée. Les erreurs sont des fonctions du `Channel` pour garder des `AppError::new("code", "phrase")` littéraux que `rust-messages.mjs` sait collecter |
| `src-tauri/src/studio_ai/` | (2026-09-29, addendum ADR-0038) « Améliorer avec l'IA » du Studio : scénario (4 intentions), prompt vidéo d'un plan, prompt d'image de la Bible, prompt de composition. Le contexte (modèle cible, limites, mode, entrées de la Bible) fait l'optimisation ; les guides par famille sont dans `prompts.rs` (`STUDIO_AI_PROMPT_VERSION`) |
| `src/lib/studio/studio-rewrite.ts`, `src/components/studio/AiRewrite.tsx` | le hook (n'écrit rien) et le champ Proposition · Accepter · Réessayer · Ignorer · Annuler, posé sous Scénario, Prompt vidéo et Prompt de l'image |
| `note-lab.html`, `src/dev/note-lab.tsx` | banc d'essai : monte l'éditeur seul, sans sidecar, avec un faux pont Tauri. **Pas une entrée de build** (`vite.config.ts` liste 4 HTML, celui-ci n'y est pas) |
| `src/test/note-markdown.test.ts` | la propriété : un document survit à l'aller-retour (corpus + 1000 docs générés) |
| `src/test/note-{preview,toolbar,rewrite}.test.tsx` | le câblage, la surface d'écriture, la révision |
| `src/components/note-editor/{BlockHandle,FormattingBar,NoteMenu,NoteImageViewer,WordProcessorToggle}.tsx` | (2026-12, lot C2) la poignée de bloc, la barre fixe facultative, leurs menus, la visionneuse d'image, la bascule |
| `src/components/note-editor/{blockOps,blockCatalog,noteEditing,noteImageInsert,tableActions,links}.ts` | (C2) déplacer/dupliquer/supprimer un bloc, le catalogue de la palette et de « Transformer en », Entrée/Retour arrière dans les encadrés, dépliables et colonnes, l'arrivée d'une image (collage, dépôt, fichier, galerie), les actions de tableau |
| `src/lib/note-word-processor.ts`, `src/styles/note-editing.css` | (C2) le réglage mémorisé de la barre fixe ; les styles de l'édition par blocs |
| `src/test/note-block-editor.test.tsx` | (C2) les interactions de l'éditeur par blocs |
| `src/lib/note-illustration.ts` | (2026-12, lot C3, ADR-0177) illustrer une note : le prompt écrit depuis un passage par un modèle texte privé, la ligne `media_jobs` (`source: note:<id>`, file `/image/generate/queue`), l'observateur unique qui copie l'image dans la note, la classe dans la galerie, échange l'attente (éditeur ouvert) ou réécrit le corps stocké, le registre des échanges, les propositions de remplacement en mémoire |
| `src/components/note-editor/{IllustrateDialog,IllustrationViews}.tsx`, `src/styles/note-illustrate.css` | (C3) la fenêtre (Dock et sélecteur de modèles du Studio, format, prix) ; l'attente sous le voile du Studio, l'échec et son geste suivant, « sur un autre appareil », l'offre de remplacement. La fenêtre est une scène prêtée (`data-stage-room="app"`) : elle et ses menus prennent le thème de l'app, la scène du Studio garde sa salle sombre |
| `src/components/studio/stage/stage.css`, `src/components/ui/Popover.tsx` | (C3) `.stage[data-stage-room="app"]` repointe les quatre jetons `--screen*` sur la surface de l'app ; un Popover `tone="stage"` reprend la salle de la scène d'où il s'ouvre (il est porté dans `body`) |
| `src/test/note-illustration.test.tsx` | (C3) la file, l'arrivée note ouverte et fermée, l'échec, l'annulation, la proposition |
| `src/lib/note-page/geometry.json`, `geometry.ts` | (2026-12, lot C4b) **la page du PDF en chiffres** : formats, marges, en-tête, pied, corps, titres, code, listes, citation, encadrés, dépliables, tableaux, images, colonnes, sommaire, couleurs. La vue Page en tire ses variables CSS (`pageVariables`, tout en points × `--pt`), le rédacteur PDF le compile (`src-tauri/src/note_document/geometry.rs`, depuis la 1.97.5) ; voir « La vue Page et le PDF » plus bas |
| `src/lib/note-page/paginate.ts` | (C4b) le portage du paginateur du rédacteur PDF (`pdf/paginate.rs` de C4a) : mêmes règles, mêmes cas de test |
| `src/lib/note-page/preference.ts` | (C4b) la vue Page allumée ou non (pour toutes les notes), le zoom, et le format **partagé avec l'export** (`os-june:note-export-paper`) |
| `src/components/note-editor/page/{PageSheet.tsx,measure.ts,plan.ts,pageBreaks.ts}`, `src/styles/note-page.css` | (C4b) la feuille, la mesure de la note relue comme les éléments du rédacteur, le plan des pages, les sauts dessinés en décorations (jamais dans le markdown, jamais dans l'historique) |
| `src/test/note-page-{paginate,geometry,view}.test.*` | (C4b) le paginateur contre les cas du rédacteur, la géométrie contre ses constantes (dès qu'il est dans l'arbre), la vue |

### Fichiers upstream modifiés

| Fichier | Modification |
| --- | --- |
| `src/components/note-editor/NotePreview.tsx` | passe par `note-markdown` et `noteEditorExtensions`, porte la barre, la palette et le panneau ; l'ancien convertisseur est supprimé |
| `src/components/note-editor/NoteEditor.tsx` | (C2) la bascule de la barre fixe après « Lire » (+2 lignes) ; (C4b) la bascule de la vue Page à côté, et le titre passé à `NotePreview` (+3 lignes) |
| `src/components/note-editor/blockViews.tsx` | (C4b) le sommaire dessine, en vue Page, les sauts entre ses entrées et le numéro de page de chaque titre |
| `src/main.tsx` | (C3) démarre `observeNoteIllustrations()` pour les deux coques (App.tsx est au plafond de taille) |
| `src-tauri/src/carpe_diem/jobs.rs` | (C3) la notification d'une image faite pour une note ouvre la note |
| `src-tauri/src/lib.rs` | `note_ai` + `note_rewrite` / `cancel_note_rewrite`, puis `rewrite_stream`, `studio_ai` + `studio_rewrite` / `cancel_studio_rewrite`, dans les **deux** listes |
| `src/lib/tauri.ts` | `NOTE_REWRITE_EVENT`, `RewriteKind`, `noteRewrite`, `cancelNoteRewrite`, `MAX_REWRITE_CHARS` |
| `src/styles/app.css` | hiérarchie des titres, listes numérotées, cases à cocher, surlignage, citation, code, filet, liens ; barre, palette, menu, panneau |
| `src/styles/tokens.css` | `--note-highlight` (clair + sombre) |
| `package.json` | `@tiptap/extension-highlight`, `@tiptap/extension-list` (épinglés en 3.27.1 comme le reste) |

### Pièges

- **Le fichier d'abord, la surface ensuite.** Tout contrôle ajouté à la barre
  doit être écrivable par `docToMarkdown` avant d'exister. C'est pour ça que
  `underline` est **désactivé** dans StarterKit : markdown n'a pas de souligné,
  et une marque que l'éditeur accepte et que le fichier ne peut pas écrire est
  exactement le bug qu'ADR-0037 supprime.
- **Le test dérive son schéma de `noteSchemaExtensions()`**, pas d'une liste
  recopiée. Un convertisseur testé contre un schéma qui a dérivé ne prouve
  rien, et ce qu'il raterait est une perte de données silencieuse.
- **Aucune emphase n'est partagée entre deux nœuds de texte** dans le
  sérialiseur. Partager produit des séquences asymétriques (`***x*y**`) que
  seule la pile de délimiteurs complète de CommonMark sait relire. Ne pas
  « optimiser » ça.
- **`isAllowedUri`, jamais `protocols`.** L'option `protocols` *enregistre* des
  schémas auprès de linkify, elle n'en restreint aucun : la lister avec
  http/https/mailto ne filtre rien et fait avertir linkify. Une note contient
  du texte écrit par un modèle et des transcriptions ; `javascript:` n'a rien à
  faire dans un lien cliquable.
- **Une révision ne remplace jamais du texte que le modèle n'a pas vu.** La
  plage peut s'élargir jusqu'au bloc (ou à l'élément de liste s'il ne contient
  rien d'autre), jamais jusqu'à la liste entière : les puces voisines n'ont pas
  été envoyées.
- **La plage suit les modifications concurrentes.** Le panneau ne verrouille
  pas l'éditeur : sans `transaction.mapping`, taper pendant la réécriture puis
  accepter écrase le mauvais texte. Le test le prouve — vérifier qu'il **échoue**
  si on retire le suivi avant de toucher à cette zone.
- **Un champ de la barre qui prend le focus blure l'éditeur.** La barre doit
  rester montée tant qu'elle possède un champ ouvert (`onFieldOpenChange`),
  sinon elle disparaît sous les doigts. Vaut pour le lien, la langue cible et
  l'instruction libre.
- **La palette `/` est desktop seulement**, et c'est une décision : elle
  s'ancre au curseur, et sur un téléphone le curseur est juste au-dessus du
  clavier. La barre ancrée offre les mêmes blocs.
- **`note_ai` ne touche pas à `june-api/`** (ADR-0027). Les prompts sont le
  produit ; c'est eux qu'on change quand une réécriture déçoit.
- **Une seule réécriture peut changer la structure** : `restructure`. Un test
  vérifie que la dérogation n'apparaît que dans ce prompt.

### La vue Page et le PDF (lot C4b, 2026-12)

La vue Page ([ADR-0178](docs/adr/0178-the-page-view-replays-the-pdf-writers-pagination.md)) annonce ce que donnera l'export PDF de C4a (ADR-0176) : même
papier, mêmes marges, même typographie (Helvetica sans crénage, Courier pour
le code), mêmes règles de coupe. Depuis la fusion des deux branches (1.97.5), il n'y a plus qu'une source :
`src/lib/note-page/geometry.json`, que la vue importe et que le rédacteur
compile (`src-tauri/src/note_document/geometry.rs`, `include_str!` + serde).
Papiers, marges, en-tête et folio, corps, titres, code, listes, citations,
encadrés, dépliables, tableaux, images, colonnes, sommaire, cartes de lien et
couleurs passent par `PAGE` ; les PDF d'échantillon (`export_sample`) sont
identiques octet pour octet avant et après. `src/test/note-page-geometry.test.ts`
échoue si une constante de page revient dans le rédacteur. La préférence de
papier est une : `setPaperPreference` / `pageSettings().paper` de
`preference.ts` passent par `preferredPaper` / `setPreferredPaper` de l'export
(même clé `os-june:note-export-paper`, même choix par région) et ne gardent que
l'abonnement (`usePageSettings`). `paginate.ts` et `pdf/paginate.rs` répondent
toujours aux mêmes cas (les trois premiers tests de
`note-page-paginate.test.ts` sont ceux du Rust) : toute règle changée d'un côté
se change de l'autre, test compris.

**Vérifié contre un vrai PDF** : la note d'échantillon de C4a
(`sample.rs`, 38 pages, sommaire de 60 titres, tableaux, images, encadrés,
colonnes, dépliables, code, sauts écrits) chargée dans la vue Page
(`note-lab.html?md=…&assets=…`), A4 et Lettre, Chromium et WebKit, 100 % et
ajusté : même nombre de pages, chaque page s'ouvre sur les mêmes mots, chaque
titre sur la même page ; les lignes tombent à moins de 1,5 pt de celles du
PDF.

**Écarts connus**, qui ne déplacent pas une coupe sur l'échantillon :

- L'en-tête d'un tableau coupé n'est pas répété en haut de la page suivante
  (le PDF le répète) ; la vue le dit par la place qu'elle garde, pas par la
  ligne.
- Des colonnes plus hautes que 90 % d'une page s'empilent dans le PDF ; la
  vue les garde côte à côte (et les mesure d'un bloc).
- Le sommaire de la vue garde ses entrées sur une ligne chacune comme le
  PDF, mais ses points de conduite sont un pointillé, pas des points espacés.
- Les hauteurs de ligne viennent du navigateur : à moins d'un point près,
  pas au millième.

### Pièges de la vue Page

- **Les sauts sont des décorations**, jamais des nœuds : rien n'entre dans le
  markdown ni dans l'historique (`addToHistory: false`). Le sommaire est un
  atome sans position intérieure : ses sauts et ses numéros de page passent
  par l'état du plugin (`useContentsPages`), pas par un widget.
- **La mesure ôte les sauts déjà dessinés** avant de mesurer, sinon elle
  poursuit ses propres décorations ; elle s'arrête quand un plan ne change
  rien (au quart de point) et au bout de `SETTLE_LIMIT` passes sans édition.
- **Un paragraphe vide est de l'espace** pour le rédacteur, pas une ligne : il
  n'ouvre jamais de page, et celui qui ferme la note n'en ajoute pas.
- **Ce qui ouvre une page n'a pas de marge au-dessus** (`.note-page-gap + *`),
  sinon l'en-tête courant remonte de l'espace avant le titre.
- **Les règles de liste excluent `.note-toc-list`** : le sommaire est un `ol`,
  et la vue Page lui donnerait des numéros et un retrait.
- **Les filets des tableaux sont peints** (`box-shadow`), pas des bordures :
  une bordure ajoute son épaisseur à chaque rangée, ce que le PDF ne fait pas.

### La note au téléphone (lot C5, 2026-12)

Pas de palette `/` ni de poignée au-dessus d'un clavier : la barre ancrée
(`SelectionToolbar` en mode `docked`) est la seule entrée.

- **Ordre de la barre** : Insérer un bloc, Insérer une image, puis les outils
  du bloc sous le curseur (lignes et colonnes d'un tableau, image générée de
  remplacement d'une image choisie), titres, listes, marques, lien, réécrire,
  demander. Elle suit chaque transaction de l'éditeur (`useReducer`), car elle
  reste montée pendant que le curseur bouge.
- **Le menu des blocs lit `BLOCK_ENTRIES`** (`DockedInsert.tsx`), jamais une
  liste recopiée ; les trois entrées d'image du catalogue y deviennent une
  ligne « Image » qui ouvre les sources du téléphone : photothèque et appareil
  photo (deux `<input type="file">` cachés dans `NotePreview`, comme les apps
  du Studio, qui passent par `insertImageFiles`, donc les refus du collage),
  Fichiers (le dialogue Rust), la galerie, une image générée.
  `note-mobile.test.tsx` échoue si une entrée du catalogue n'est plus atteignable.
- **Un tableau ou un séparateur va sous la ligne** (`toLineEnd` dans
  `blockCatalog.ts`), au lieu de la couper là où le pouce a posé le curseur.
- **`.editor-content` a `min-width: 0`** : sans lui, un tableau plus large que
  l'écran élargissait toute la note (483 px sur 390).
- **Pastille d'enregistrement cachée pendant l'écriture**, barre ancrée pleine
  (pas de verre) ; la note garde la place du clavier et de la barre sous le
  curseur (`scrollMargin`, `paddingBottom`).
- **16 px dans chaque champ** au pointeur grossier (légende, adresse de carte,
  champs de la barre, cellules) et **aucun survol hors de
  `(hover: hover) and (pointer: fine)`** dans les feuilles de la note : tous
  deux gardés par `note-mobile.test.tsx`.
- **Banc** : `note-lab.html?shell=phone&mobile=1` monte le vrai
  `NoteDetailScreen` dans `.mobile-shell` (`&seed=blocks` : tous les blocs ;
  `&c3=wait|fail|offer` : Illustrer).

## Interroger ses notes (2026-09-04)

Une question posée dans la palette ⌘K (ou sous la recherche du téléphone)
reçoit une réponse tirée des notes, chaque affirmation citant sa note, et la
liste exacte des passages envoyés sous la réponse
([ADR-0044](docs/adr/0044-an-answer-over-the-notes-cites-passages-the-app-chose.md)).

### Fichiers ajoutés

- `src-tauri/src/ask/mod.rs` : la commande `ask_notes` (retrieval FTS5 via
  `search_note_context`, prompt versionné `ASK_PROMPT_VERSION`, résolution
  des `[n]` en notes, indices inventés nommés). Rien dans `june-api/`.
- `src/components/ask/AskNotesPanel.tsx` : le panneau (réponse, citations
  cliquables, « What was sent »), `looksLikeAQuestion`, `answerParts`.
- `src/test/ask-notes-panel.test.tsx`.

### Fichiers upstream modifiés

- `src-tauri/src/lib.rs` : `pub mod ask` + `ask::ask_notes` dans les deux
  `generate_handler!`.
- `src-tauri/src/june_api.rs` : `record_egress` lit
  `egress_ledger::current_context()` (purpose + note_id du scope).
- `src-tauri/src/egress_ledger.rs` (fork) : `scoped` / `current_context`
  (task-local tokio).
- `src/components/sidebar/Sidebar.tsx` : groupe « Ask » en tête de la
  palette quand la requête se lit comme une question ; overlay portail
  `.ask-overlay` qui survit à la fermeture de la palette.
- `src/lib/tauri.ts` : `askNotes`, `AskAnswerDto`, `AskSourceDto`.
- `src/styles/app.css` (`.ask-*`), `src/styles/mobile.css`
  (`.mobile-ask*`), `src/components/mobile/screens/NotesScreen.tsx`
  (bouton « Ask your notes »).

### Streaming (2026-09-04)

- `ask_notes` accepte un `requestId` optionnel : avec, la réponse arrive en
  deltas sur l'événement `june://ask` (`{ requestId, phase: "delta", text }`)
  et la valeur de retour reste la réponse entière avec ses citations ;
  `ask_cancel(requestId)` arrête le flux (registre `RUNNING` + `Notify`,
  même forme que `note_ai`). Le panneau ferme = annulation.

### Questions de suite (2026-09-04)

- `AskNotesRequest.history: Vec<AskTurn>` : le panneau garde le fil
  (question, réponse) et l'envoie avec la question suivante ;
  `build_messages` reconstitue la conversation (4 derniers tours, sans
  passages), `retrieval_terms` emprunte les mots de la question précédente
  quand la suite en a moins de deux (« et qui décide ? »). Le panneau
  replie les tours précédents (`<details>`) et propose « Ask a follow-up… ».

### Portée à une note (2026-09-04)

- `AskNotesRequest.note_id` : « Ask this note » depuis l'en-tête de la note
  (`NoteEditor.onAskNote`, `AskNoteOverlay` qui demande la question puis
  montre le même panneau). Côté Rust, `retrieve_passages(..., note_id)` et
  `semantic_passages(..., note_id)` filtrent, et `fuse_within_note` fusionne
  par texte plutôt que par note (plusieurs passages d'une même note).

### Pièges

- Le modèle ne choisit jamais les passages ni ne donne de timestamp : il
  numérote, l'app résout (même discipline qu'ADR-0027).
- Une ligne du registre ne porte qu'un `note_id` : il n'est renseigné que si
  tous les passages venaient de la même note ; la liste « What was sent »
  est la vérité par requête.

## Démarrage mesuré, registre de schéma, chunks (2026-09-04)

- `src-tauri/src/diagnostics.rs` : `mark(label)` / `startup_marks()` ; jalons
  `run` (lib.rs), `database open` et `migrations` (db/migrations.rs),
  `sidecar setup` (lib.rs). Ils sortent dans le log et dans le rapport de
  diagnostic (« ## Startup »).
- `src-tauri/src/db/migrations.rs` : table `schema_migrations` (nom, checksum
  SHA-256 du fichier, date). `replay` / `replay_statements` sautent un fichier
  déjà enregistré avec le même checksum ; les `ensure_column` continuent de
  tourner à chaque lancement. Test : deux passes, la seconde ne rejoue rien.
- `src-tauri/src/db/repositories/passages.rs` : module enfant de
  `repositories` (accès à `pool`), pour que le fichier du store ne grossisse
  plus (cliquet de taille).
- `src/main.tsx` : les deux shells sont chargés paresseusement (chunks
  séparés) ; `src/app/lazy-views.tsx` : Réglages et Studio à la demande ;
  `src/components/studio/studio-keys.ts` : les clés de stockage du Studio
  sorties de la vue pour que le shell ne l'importe plus statiquement ;
  `vite.config.ts` : `manualChunks` `editor` / `motion` / `flow` / `react`.

## Clavier et focus des surfaces modales (2026-09-04)

- `src/lib/modal-focus.ts` : `useModalFocus(ref, { open, onClose,
  initialFocusSelector, lockScroll, restoreFocus })` ; pile de jetons pour
  que seule la surface du dessus écoute Escape/Tab ; écoute en phase de
  capture. Test : `src/test/modal-focus.test.tsx`. Règle : `spec/modal-focus.md`.
- Fichiers upstream modifiés : `src/components/ui/Dialog.tsx` (les effets
  inline remplacés par le hook), `src/components/sidebar/Sidebar.tsx`
  (palette : ref + hook, plus d'effet rAF de focus ni de branche Escape).
- Fichiers fork modifiés : `AskNotesPanel.tsx`, `mobile/ActionSheet.tsx`,
  `mobile/ModelSheet.tsx`, `mobile/screens/studio/StudioLightbox.tsx`.

## Parcours applicatifs (2026-09-04)

- `src/test/app-journeys.test.tsx` : cinq parcours au niveau de `App` (lancer
  et ouvrir une note, recherche palette, « Ask your notes », Réglages ›
  Stockage chargé à la demande, hors-ligne puis « Retry all »).
- `src/test/helpers/fake-bridge.ts` : `fakeBridge(actual, scripted)` garde
  les constantes du vrai `src/lib/tauri`, remplace chaque fonction par un
  no-op résolu, et prend les bindings scriptés par le test. Pièges : importer
  le helper *dans* la factory `vi.mock` (hissée) ; le shell démarre sur
  l'agent (cliquer « Meeting notes » d'abord) ; `isPrimaryShortcut` refuse
  meta+ctrl ensemble ; le bouton « Retry all » est désactivé hors-ligne
  (avancer la sonde de 30 s avec les faux timers).

## Export Markdown et Rapports sur iPhone (2026-09-04)

- `src-tauri/src/note_export.rs` : `note_markdown` (titre en H1 + corps
  édité sinon généré), `safe_file_stem`, `suggested_file_name`. Depuis
  2026-12-04 (ADR-0176), la commande `export_note_markdown` a disparu :
  l'export passe par `note_document::export::note_export_document`
  (Markdown, PDF, Word ; les deux listes de commandes). Binding :
  `src/lib/note-export.ts`.
- `src-tauri/src/diagnostics.rs` : `diagnostics_report_text` (partagé) ;
  binding `src/lib/diagnostics-report.ts` ; écran `ReportsScreen`
  (`mobile/screens/SectionScreen.tsx`), section `reports` dans `nav.ts`,
  ligne dans `SettingsScreen`, route dans `MobileApp`.
- `src/app/tab-meta.tsx` : `tabMeta` + `agentSessionTabTitle` sortis de
  `App.tsx` (cliquet de taille) ; `NoteEditor` reçoit `onExport` (format, papier).

## L'agent desktop cherche comme « Ask » (2026-09-04)

- `src-tauri/src/hermes/june_context_mcp.py` : `search_meeting_notes` passe
  par FTS5 (`notes_fts` + `transcripts_fts`, bm25, un résultat par note,
  notes avant transcriptions) avec les mêmes mots de contenu qu'`ask/`
  (`content_terms`, stop-words FR/EN) ; repli LIKE sur `OperationalError`
  (base sans l'index). La réponse garde sa forme (+ `terms`).
- Test : `src/test/june-context-mcp.test.ts` pilote le vrai module avec le
  `python3` de la machine sur une base synthétique (sauté sans python3).
- ADR 0003 : le doublon du fork (image generation) devient
  `docs/adr/0045-…` avec une note de renumérotation ; lien de CONTEXT.md
  mis à jour.

## « Ask » par le sens (2026-09-04, ADR-0046)

- `src-tauri/migrations/022_note_passages.sql` ; méthodes dans
  `db/repositories/passages.rs` (`passage_source`, `replace_passages`,
  `notes_with_stale_passages`, `passages_missing_embedding`,
  `set_passage_embedding`, `passages_with_embeddings`, `passages_counts`,
  `clear_passages`, `note_titles`).
- `src-tauri/src/ask/semantic.rs` : réglage `ask.json` (`semantic`, défaut
  vrai), découpe (`chunk_body`, `chunk_turns`, hash de source),
  `refresh_note` / `refresh_stale` / `backfill` / `catch_up`, recherche
  cosinus + `fuse` (RRF par note), commandes `ask_index_status` et
  `set_ask_settings` (les deux listes). Hooks : `background::sweep` et
  `agent_notes::announce`.
- `memory/recall.rs` : `embed`, `encode/decode_embedding`,
  `cosine_similarity` passés `pub(crate)` ; l'appel `/embeddings` écrit une
  ligne du registre (purpose `embeddings`).
- Tests : `tests/note_passages.rs`, tests unitaires dans `semantic.rs`,
  `src/test/semantic-ask-card.test.tsx`.

## L'app dans la langue de la personne (2026-09-05, ADR-0047)

- `src/lib/i18n.ts` : `t(sentence, vars)`, la phrase anglaise est la clé ;
  `initLocale` / `setLocaleChoice` / `intlLocale` ; `src/lib/i18n-react.ts`
  (`useLocaleVersion`, le shell est re-monté au changement). Catalogues :
  `src/locales/en.json` (liste), `fr.json` (complet), `backend-messages.json`
  (littéraux `AppError::new`, passés par `messageFromError`).
- Outils : `scripts/i18n/codemod.mjs` (JSX texte, runs simples, attributs de
  copie), `literals.mjs` (propriétés `label:`/`title:`…, sinks `setStatus`…),
  `extract.mjs` (`pnpm i18n:extract` / `i18n:check`, en CI),
  `rust-messages.mjs`. Ces deux codemods à sec = le garde
  `src/test/i18n-guard.test.mjs` ; le catalogue = `i18n-catalog.test.ts`.
- Réglage Langue : `appearance-options.tsx` (desktop, sorti d'AppSettings
  pour le cliquet) + `mobile/screens/SettingsScreen.tsx`.
- Pièges : `JsxText.getText()` mange les espaces de tête (utiliser
  `getFullText`) ; les entités (`&quot;`) d'un attribut arrivent brutes ;
  `toLocale*String(undefined)` doit devenir `intlLocale()` ; pas de types
  node dans tsconfig (les tests qui lancent node sont en `.test.mjs`).
- Limite documentée : un message Rust construit par `format!` reste en
  anglais.

### Quatre langues de plus (2026-10-08, addendum ADR-0047)

Commit `92e87e03` : allemand, italien, espagnol et portugais du Brésil
(`src/locales/{de,it,es,pt-BR}.json`, glossaires `scripts/i18n/glossary.*.json`,
`scripts/i18n/verify-catalogs.mjs`).

| Fichier upstream | Changement | Re-merge |
|---|---|---|
| `src/components/settings/AppSettings.tsx` | Réglage Langue : le `SegmentedControl` devient un `Select` (Système et six langues) | Réappliquer |
| `src/test/app-settings.test.tsx` | Test : chaque langue sous son propre nom, le choix bascule | Réappliquer |

## Extension de partage iOS (2026-09-05, ADR-0048)

- `src-tauri/gen/apple/ShareExtension/` (`ShareViewController.swift`,
  `Info.plist`, `.entitlements`) ; cible `os-june_Share` dans `project.yml`,
  embarquée par l'app ; App Group `group.xyz.carpediem.subrosa` sur les deux
  entitlements. Régénérer : `mkdir -p src-tauri/gen/apple/assets && (cd
  src-tauri/gen/apple && xcodegen generate)` (le dossier `assets` est produit
  par `tauri ios build` et absent hors build). Compilation seule :
  `xcodebuild -target os-june_Share -sdk iphonesimulator CODE_SIGNING_ALLOWED=NO`.
- `src-tauri/src/share_inbox.rs` : `import_shared_item` (mobile seulement,
  préfixe allowlisté dans `tests/shared_commands.rs`) ; conteneur via
  `NSFileManager containerURLForSecurityApplicationGroupIdentifier:` (objc2).
- `src/lib/destinations.ts` : arme `share` ; `src/lib/share-inbox.ts` ;
  `MobileApp` ouvre la note créée. `ios-release.yml` : secret
  `IOS_SHARE_PROVISION_PROFILE` + mapping dans ExportOptions ; étapes ASC
  dans `HANDOFF.md`.
- Release 1.62.0 : retirer `Externals` des sources XcodeGen et les deux
  `libapp.a in Resources` du projet committé ; garder `libapp.a in Frameworks`.
  Les profils renouvelés par Xcode imposent l'export automatique ; la lane lit
  `IsXcodeManaged`, réserve les UUID à l'export manuel et accepte `upload=false` pour valider la signature
  sans envoyer un build déjà livré. Les deux profils App Store avec App Groups
  ont été vérifiés et installés dans les secrets GitHub le 2026-09-05.

## Préparation à la diffusion (2026-09-05)

- `StudioStart.tsx` et `studio-start.css` : entrée du Studio par objectif,
  compteurs dérivés du catalogue ; `StudioView` conserve les onglets stockés.
  `MediaModelPicker.tsx` et son CSS : recherche commune des modèles et
  familles vidéo, sans déduire leurs capacités des noms.
- `app/recoverable-view.tsx`, `useDesktopBootstrap.ts` et
  `app/mobile/useMobileBootstrap.ts` : reprises explicites des écrans et du
  chargement des notes. `main.tsx` et les vues chargées à la demande gardent
  une interface visible pendant le chargement et après un échec.
- `agent_lite` : propriété exclusive du tour, revérification avant reprise et
  refus explicite d’un tour dont les pièces jointes ont été perdues. Tests
  extraits dans `agent_lite/tests.rs` ; addendum d’ADR-0018.
- `scripts/i18n/rendered-copy.mjs` complète les anciens contrôles : tous les
  TSX livrés passent ses branches et gabarits par `t()`. Les catalogues et les
  messages indirects ont été audités. `hero-content.tsx` et
  `sidebar-context.tsx` gardent les grandes vues sous leur limite existante.
- `model-privacy.ts` : politique explicite du catalogue prioritaire ; ne pas
  réintroduire de promesse de chiffrement côté client à partir d’un badge.
- Les deux entitlements iOS et leurs propriétés XcodeGen gardent
  `group.xyz.carpediem.subrosa`. Une compilation ne prouve pas que les profils
  Apple accordent ce groupe : vérifier les profils avant de publier.
- `carpe_diem/artifact_format.rs` reconnaît le format réellement reçu et saute
  les métadonnées ID3 en flux. `media.rs` utilise cette détection pour les
  sauvegardes base64 et les téléchargements : ne pas réintroduire une extension
  fondée seulement sur le format demandé ou sur la présence d’ID3. Les formats
  audio associés restent reconnus dans la galerie, les blobs mobiles et les
  entrées des flux. `workflow/engine.ts` reçoit le type MIME reconnu du stockage
  natif et le transmet aux sorties ; `workflow-run.ts` le restaure aussi à la
  reprise. `catalog.ts` traduit et localise les estimations de crédits.
- `src-tauri/tests/note_passages.rs` fixe l’heure d’indexation de son jeu de
  données avant une édition simulée : le test ne doit pas expirer à une date
  de calendrier réelle.
- Résultats, captures et contrôles de sortie restants :
  [rapport de validation](docs/qa/2026-09-05-public-readiness.md).

## Escape hatch dev
- `SUBROSA_DEV_API_KEY` (env, **debug uniquement**) : injecte la clé sans passer par le trousseau, pour
  `pnpm tauri:dev` (le trousseau refuse un item créé par un autre binaire). Jamais compilé en release.
- Sur simulateur iOS : `SIMCTL_CHILD_SUBROSA_DEV_API_KEY=cdm_… xcrun simctl launch booted xyz.carpediem.subrosa`.

---

## Comptes optionnels, synchronisation et site (2026-09-14)

L’implémentation ajoute `subrosa-cloud/`, `website/` et `src-tauri/src/account/`.
Les frontières et limites sont décrites dans ADR-0049/0050 et
`docs/accounts-sync-contract.md`. Aucun changement d’API d’inférence n’est ajouté
à `june-api/`, aucun compte OS Accounts n’est réintroduit.

Points de relecture lors d’un cherry-pick :

- `lib.rs` et `background.rs` : setup/commandes partagées et sweep natif.
- `db/migrations.rs`, migration 023 : outbox atomique, révisions et conflits.
- `carpe_diem/settings.rs` : URL + clé activées ensemble dans le trousseau ;
  validation authentifiée gratuite avant restauration d’une configuration.
- `carpe_diem/media.rs`, `sidecar.rs`, `memory/recall.rs` : instantané cohérent
  des identifiants et de leur destination ; fichiers Studio finis enregistrés.
- `hermes_bridge.rs` : miroir borné de l’historique visible, sans importer les
  outils, autorisations, sessions runtime ou rôles cachés.
- Shells desktop/mobile, réglages et onboarding : compte optionnel, consentement,
  reprise de bibliothèque et revue des conflits ; textes via le catalogue.
- La CI `accounts-site.yml` vérifie le service, PostgreSQL, le conteneur et le site.
  Elle ne déploie pas et ne publie aucune nouvelle application.

Le site privé de prévisualisation n’ouvre pas de comptes réels. Les versions
actuellement proposées au téléchargement ne contiennent pas cette branche.

## Le téléphone tient dans son écran (2026-09-22, v1.72.0)

Trois retours iPhone avaient la même allure (« l'écran bugge ») et trois causes
distinctes, toutes lisibles dans le code.

**1. L'écran « trop large ».** Le facteur mesuré sur les captures (1,067) vaut
16/15 : un zoom automatique d'iOS au focus d'un champ en `--fs-md` (15 px sur le
téléphone), jamais défait depuis que `maximum-scale` a quitté le viewport
(49195fa5, choix d'accessibilité maintenu). Deux déclencheurs passaient sous le
garde 16 px de `mobile.css` : `.mobile-memory-add input`, déclaré plus tard à
spécificité égale, et le corps de note (`contenteditable`), que le garde ne
couvrait pas. Le garde couvre désormais les surfaces riches ;
`src/test/mobile-input-size.test.mjs` refuse toute règle mobile qui redonne une
taille sous 16 px à un champ. Filet : `src/lib/mobile-zoom.ts` défait un zoom
apparu pendant un focus sans geste de pincement. Le `body { min-width: 720px }`
du bureau est levé sous `:root[data-shell="mobile"]` (posé par `main.tsx`).

**2. L'enregistreur hors écran.** `.editor-footer` se place contre la barre
latérale du bureau via `--sidebar-w-current`, qui vaut 240 px tant que le shell
bureau ne le fixe pas, donc toujours sur le téléphone. Le shell mobile le
remet à zéro, et le pied de note prend les gouttières du téléphone.

**3. Les boutons de note en colonne.** Depuis 84512ea0, les actions de note
(`.note-header-actions`) n'avaient aucune règle écran, seulement l'impression,
et `.editor-header` est une grille : un bouton gris par ligne, **aussi sur le
bureau**. Elles vivent maintenant dans `.note-header-row` /
`.note-header-toolbar`, sur la ligne du segmenté.

### Fichiers ajoutés

`src/lib/{mobile-zoom.ts, note-preview.ts, model-names.ts}`,
`src/test/{mobile-input-size.test.mjs, mobile-zoom.test.ts, note-preview.test.ts, model-names.test.ts}`.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/components/note-editor/NoteEditor.tsx` | Segmenté + actions regroupés dans `.note-header-row` / `.note-header-toolbar`, `ghost-icon-button` sur les actions ; invite de l'éditeur via `t()` | Réappliquer |
| `src/components/note-editor/NotePreview.tsx` | Invite par défaut via `t()` | Réappliquer |
| `src/styles/app.css` | Règles de la rangée d'actions ; `.note-header-toolbar` masquée à l'impression | Réappliquer |
| `src/main.tsx` | `data-shell="mobile"` + `installZoomRecovery` sur le téléphone | Réappliquer |

## Le Studio du téléphone, en menus (2026-09-22, v1.72.0)

Retour iPhone : une erreur qui ne partait jamais, un sélecteur de modèles qui
bougeait ou ne défilait pas, et un formulaire vidéo fait de trois rangées de
pastilles avant le prompt.

- **L'échec qui revenait** était une ligne `media_jobs` relue à chaque montage :
  `reset()` existait et rien ne l'appelait. `JobFailureNotice` gagne « Fermer »
  (`onDismiss`), et `useMediaJob.start` solde l'échec précédent
  (`media_job_dismiss`) au lieu de le masquer le temps du nouveau rendu.
  `describeJobFailure` passe par `t()` et reconnaît « Insufficient USD or Diem
  balance » : derrière une clé `cdm_`, c'est le solde du fournisseur, pas les
  crédits de la personne (`backend` en paramètre).
- **Le sélecteur de modèles** (`ModelSheet`) : rendu en portail dans
  `.mobile-shell` (pas `body`, sinon le plancher 16 px des champs ne s'applique
  plus), calque qui s'arrête au clavier, liste `min-height: 0` qui défile, focus
  initial sur le titre et non sur la recherche (le clavier qui montait seul
  faisait glisser la page), coche en tête, sous-titres traduits
  (`modelSubtitle`), étoile à l'encre de la marque.
- **Menus déroulants** : `OptionSheet` (feuille de choix, focus modal) et
  `SelectRow` / `SettingsCard` remplacent les rangées de pastilles ; une seule
  « Image d'ouverture » ouvre une feuille d'actions ; références, clips, audio
  et prompt négatif passent sous « Plus d'options » ; Générer est collant et dit
  pourquoi il est grisé ; une bande « Récents » remplace la galerie complète
  sous le formulaire ; la pastille de crédits dit « -57 % » au lieu de « x0.43 ».
- **Parcours retiré du téléphone** (`FlowsPanel.tsx`, `WorkflowEditor.tsx`,
  leurs tests et leur CSS). Le moteur (`src/lib/studio/workflow*`) et le
  bureau ne changent pas. Une production lancée sur le téléphone avant la mise
  à jour ne se reprend plus que sur le bureau.

**Non fait, et pourquoi** : les titres des notifications natives (« Your video
is ready », « Your generation failed ») restent en anglais. Rust ne connaît pas
la langue choisie (elle vit dans le `localStorage` de la WebView) et aucune
notification native n'est traduite aujourd'hui. C'est un chantier transverse
(une langue confiée à Rust + une table de phrases natives), pas un correctif
Studio.

## Ranger ses notes depuis le téléphone (2026-09-22, v1.72.0)

Le téléphone savait ouvrir un dossier et y créer une note, rien d'autre : pas
de déplacement depuis la liste, pas de renommage, pas de suppression, et le
seul sélecteur (le popover de 280 px du `NoteEditor`) sortait de l'écran.

- **Un seul dossier par note, sur les deux shells.** `src/lib/note-folders.ts`
  (`moveNoteToFolder`) : retire les autres dossiers, puis ajoute. Le bureau
  appliquait déjà la règle dans `App.tsx` ; le téléphone ne faisait qu'ajouter
  (un deuxième dossier s'ajoutait au premier, et la puce nommait l'ancien).
  L'« Archive » du téléphone est un dossier géré par nom : `keep` la laisse en
  place, archiver reste un état par-dessus le projet.
- **Une feuille pour tout** (`FolderPickerSheet`) : depuis le ⋯ de la note, sa
  puce (nouvelle prop `onOpenFolderPicker` du `NoteEditor`, sans effet sur le
  bureau), l'appui long et la sélection multiple de la liste.
- **Gérer un dossier** : ⋯ dans `FoldersScreen` (Renommer, Ajouter des notes,
  Supprimer en gardant ou non les notes via `delete_folder(id, delete_notes)`) ;
  pas de ⋯ sur l'Archive, que renommer casserait. Puce « + Dossier » dans la
  liste.
- **Importer** : le champ de lien quitte la liste pour une feuille avec
  « Choisir un fichier » ; `ImportLinkBar showField={false}` garde sur la liste
  les téléchargements en cours.

### Fichiers ajoutés

`src/lib/note-folders.ts`, `src/components/mobile/{FolderPickerSheet, NameSheet,
NotePickerSheet, ImportSheet}.tsx`, `src/components/mobile/sheet-host.ts`,
`src/test/{note-folders.test.ts, mobile-note-folders.test.tsx}`.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/components/note-editor/NoteEditor.tsx` | Props `onOpenFolderPicker` et `unlistedFolderIds` transmises à `FolderChip` | Réappliquer |
| `src/app/App.tsx` | `handleSetNoteFolder` passe par `moveNoteToFolder` | Réappliquer |

## Onglet Assistants, Recharger, Raccourcis iPhone (2026-09-22, ADR-0060, v1.72.0)

- **L'onglet Dictée devient « Assistants ».** `AssistantsScreen` (dans
  `AssistantsDialog.tsx`) rend la bibliothèque comme écran d'onglet : ni
  couche, ni piège de focus, ni bouton fermer. Les boutons « Mes assistants »
  du Chat disparaissent sur le téléphone (le bureau garde le dialogue et
  `AssistantLauncher`). La dictée devient un écran poussé depuis Notes (bouton
  « Dicter » à côté d'« Enregistrer »), `autoStart` pour une action Raccourcis
  ou `dictation?start=1`, jamais pour une notification.
- **Recharger marchait nulle part sur iPhone** : `os_accounts::open_in_browser`
  lançait `xdg-open`. Sur iOS il passe maintenant par Safari via un
  `AppHandle` gardé au démarrage (`open_url::remember_app`), ce qui répare
  aussi « Obtenir une clé », le lien communauté et les rapports. Nouvelle
  commande `carpe_diem_open_top_up` (deux listes) : `<site du compte>/account/top-up`.
- **Raccourcis (ADR-0060)** : trois App Intents Swift dans la cible app
  (`gen/apple/Sources/os-june/Intents`), `intent_inbox.rs` (mobile seul),
  `useDestinationQueue` (les adresses attendent que le shell soit prêt ;
  balayage de la boîte au retour au premier plan), garde anti-rejeu de l'URL
  de lancement dans `destinations.ts`, `chat?q=` pré-remplit sans envoyer.
  `project.yml` : `SWIFT_VERSION`, `PRODUCT_MODULE_NAME: SubRosaApp`
  (collision avec le module de l'extension), AppIntents en lien faible,
  `CFBundleLocalizations`. La ligne « App Intents / Live Activity NON faits »
  plus haut est dépassée pour les App Intents.

### Pièges

- ⚠️ **`xcodegen generate` réécrit l'`Info.plist`** depuis `project.yml`, qui ne
  porte pas `ITSAppUsesNonExemptEncryption` (retiré du yml exprès, gardé dans
  le plist committé). Après une régénération, remettre le plist committé et
  n'y ajouter que les clés voulues.
- ⚠️ **Deux modules Swift du même nom** (l'app et l'extension s'appellent
  « Sub Rosa ») cassent le build dès que l'app compile du Swift.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/os_accounts.rs` | `open_in_browser` iOS vers Safari | Fork-only (shim), réappliquer |
| `src-tauri/src/lib.rs` | `intent_inbox`, `open_shortcuts_app`, `carpe_diem_open_top_up`, `remember_app` | Réappliquer |
| `src/app/App.tsx` | Destination `assistants` | Réappliquer |

## Des titres de conversation qui disent le sujet (2026-09-22, v1.72.0)

Un chat était titré une fois, à la création, par les 64 premiers caractères du
premier message : un historique de demi-phrases, et « [Image: IMG_0042.jpg] »
pour un chat ouvert par une photo. `suggest_agent_session_title` existait ; le
téléphone l'appelait et jetait la réponse.

- **`src-tauri/src/chat_titles/`** (`mod.rs`, `prompt.rs` avec
  `CHAT_TITLE_PROMPT_VERSION`). Un marqueur `agent_task_titles` (migration 031,
  **locale**, ni synchronisée ni archivée : une colonne sur `agent_tasks`
  ferait rejeter chaque révision par les versions plus anciennes,
  `sync.rs` refuse les colonnes inconnues) est écrit dans la transaction de la
  première réponse (`persist_answer`), seulement pour un chat général (ni
  assistant personnalisé, ni session Hermes, ni fork). Génération détachée
  (`BackgroundTask`), reprise par `background::sweep` (ADR-0018), 3 essais.
- **Compare-and-set** sur le titre attendu : un renommage (commande
  `rename_agent_task`, deux listes) ou un titre venu d'un autre appareil gagne
  toujours ; `updated_at` n'est pas touché (l'historique ne se réordonne pas).
  Événement `june://chat-title`.
- **La liste** : `list_agent_tasks` renvoie `GeneralTaskList` (la tâche aplatie
  + `lastMessagePreview` nettoyé + `lastMessageRole`) ; sections Aujourd'hui /
  Hier / 7 derniers jours / Plus ancien, heure, recherche, « Renommer » au
  glisser, libellé VoiceOver d'une phrase, titre sur deux lignes.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/commands.rs` | `list_agent_tasks` renvoie `GeneralTaskList` (somme nulle) | Réappliquer |
| `src-tauri/src/background.rs` | `chat_titles::resume_pending` dans le sweep | Réappliquer |
| `src-tauri/src/db/migrations.rs` | Migration 031 | Réappliquer |

## YouTube sur le téléphone : la course, rendue visible (2026-09-22, v1.72.0)

Le téléphone refusait un lien YouTube par une phrase anglaise construite avec
`format!` (donc intraduisible), qui disait ce qui était impossible et jamais
ce qui l'était. La course (ADR-0054) n'apparaissait que si un autre appareil
était relié, sans jamais dire comment en relier un. Relayer par le serveur a
été mesuré puis écarté (annexe de l'ADR-0054 : vérification anti-robot sur
l'adresse du VPS).

- `ImportLinkBar` : sur le téléphone, une page vidéo affiche « l'ordinateur
  peut la lire », puis soit « Envoyer à <appareil> », soit la marche à suivre
  (compte des deux côtés, yt-dlp et « Exécuter les liens envoyés par vos
  autres appareils » dans Réglages › Import / export), avec un bouton vers le
  compte. Props `initialUrl`, `onOpenAccount`.
- Un lien vidéo **partagé** depuis une autre app n'est plus une erreur :
  `import_shared_item` renvoie `kind: "platform"` avec l'`url`, et le shell ouvre
  la feuille Importer dessus. Même traitement pour `subrosa://import?url=`
  (prévisualisation d'abord).

## La planche personnage 3×3 (2026-09-29, ADR-0066)

Un rôle de référence `sheet` pour les personnages : neuf vues d'une même personne
dans une grille fixe. Elle sert à composer les premières images et donne un
portrait et un profil à découper. Elle n'est **jamais** envoyée à un modèle vidéo.

| Fichier | Rôle |
| --- | --- |
| `src/lib/studio/bible/sheet.ts` | le découpage : `gridBounds` retire la marge unie que le modèle dessine autour de la grille, `sheetCell` coupe en tiers avec un retrait (5 %), `cutSheet` sort le portrait (case 3) et le profil (case 5) en PNG depuis une data URI (canvas jamais « tainted ») |
| `src/lib/studio/bible/{types,portrait}.ts` | le rôle `sheet` (personnages seulement), `SHEET_LAYOUT` : le gabarit que le découpeur lit |
| `src/lib/studio/project-production.ts` | `compileBibleReference` : une planche part du portrait via un modèle d'édition (`imageEdit` + nœud `asset`) quand il y en a un, sinon du texte, en 1:1 |
| `src/lib/studio/projects.ts` | `imagePrompts` par rôle (l'ancien `imagePrompt` vaut pour tous les rôles sauf la planche), `editModelId`, `referencePromptOf`, `sheetSource` |
| `src/components/studio/ProjectBible.tsx` | note explicative, choix du modèle d'édition, bouton « Découper le portrait et le profil » sur une planche |
| `src-tauri/src/bible.rs` | `ROLES` accepte `sheet`, pour que la bibliothèque globale ne refuse pas une planche copiée |

Pièges :

- **Trois endroits décrivent la même grille** : `SHEET_LAYOUT`, `SHEET_CUTS` et
  `studio_ai::prompts::SHEET_RULE`. Qui en change un change les trois.
- **Le découpage est positionnel.** Testé sur une vraie planche : la grille est
  respectée, mais il y a une marge autour. Sans `gridBounds`, les tiers
  tombaient sur les bordures.
- `referenceStack` n'énumère pas `sheet` : c'est ce qui la tient hors de la
  vidéo. Ne pas l'ajouter « parce que c'est la meilleure ancre ».

## Composer la première image d'un plan (2026-09-29)

Le compositeur d'image de départ existait, mais seulement en image vers vidéo et
en référence. Il est maintenant dans tous les modes sauf « Suite du plan
précédent ».

| Fichier | Rôle |
| --- | --- |
| `src/components/studio/OpeningComposer.tsx` | 3 emplacements numérotés (« Image 1… »), remplis depuis la Bible (`composeReference` : planche > portrait > profil pour un personnage, plan large pour un lieu, détail pour un objet) ou la galerie ; réordonnables ; prompt rédigé par l'IA (`studio_rewrite`, `kind: composition`) ; choisir une image fait passer un plan texte (ou référence sans image de départ) en image vers vidéo, et l'annonce |
| `src/lib/studio/edit-image.ts` | `composeImages(…, { aspectRatio })` : un format passe par `/image/multi-edit`, **même pour une seule image** |
| `src/lib/studio/workflow/{schema,engine}.ts` | paramètre `aspectRatio` du nœud `imageEdit`, envoyé en `aspect_ratio` sur la file multi-edit |
| `src/lib/studio/project-production.ts` | `compileOpeningImage(shot, name, catalog, aspectRatio)` et `openingImageModel` : le modèle d'édition automatique par défaut, au format du projet |

Pièges :

- **`aspect_ratio` vérifié en réel (2026-09-29)** : `seedream-v5-lite-edit` via
  `/image/multi-edit/queue`, une planche carrée en image 1 et un décor 16:9 → une
  sortie en 2672×1504 (16:9). `/image/edit` suit sa seule entrée, d'où le détour
  par multi-edit dès qu'un format est demandé.
- `seedream-v5-lite-edit` refuse le chemin synchrone (`409 MODEL_REQUIRES_ASYNC`) :
  la composition passe toujours par la file, ce que `nativeQueuedImage` fait déjà.

## La musique du film (2026-09-29, ADR-0067, v1.78.0)

Un onglet « Musique » entre Bible et Médias. La musique est lue dans le scénario
comme la Bible, puis produite comme les plans : un seul morceau sous tout le film,
ou un cue sheet. Chaque cue est ancré sur des plans et a ses prises.

| Fichier | Rôle |
| --- | --- |
| `src/lib/studio/score.ts` | le modèle (`ProjectScore`, `ProjectCue`), `cueShots`/`cueSeconds` (somme des plans + 2 s), `musicLength` (accroché à la plage du modèle), `projectScore` (répare un morceau unique, id stable `whole-film`), `acceptProposal` |
| `src/lib/studio/project-production.ts` | `shotVideoModel`/`shotSeconds` (le routage du plan, partagé avec l'éditeur), `scoreCues`, `cueLength`, `compileCue` |
| `src/lib/studio/workflow/compile.ts` | `CompileInput.score` : un nœud `score-<cue>` par cue ; `pickMusicModel` exclut les bruitages ; `resolveShotDuration` |
| `src/lib/studio/workflow/engine.ts` | le nœud musique suit `musicCapabilities` : paroles et `force_instrumental` seulement pour un modèle qui chante |
| `src-tauri/src/score/` | `score_propose` : une complétion transitoire, `SCORE_PROMPT_VERSION`, réponse en numéros de plans, bornée, triée, sans chevauchement |
| `src-tauri/src/studio_ai/` | `kind: musicPrompt` + `MUSIC_PROMPT_TASK` + `music_family_guide` |
| `src/components/studio/ProjectMusic.tsx` | l'onglet : frise des plans et des cues, éditeur de cue, prises audio, chambre noire audio |
| `src/lib/studio/score-montage.ts` | `placeScore` : « Placer la musique » pose la prise active de chaque cue au début du clip de son premier plan (quelle que soit la prise utilisée), jusqu'à la fin de son dernier plan + 2 s, coupée si plus longue, fondus 0,5 s / 1,5 s ; remplace son propre placement précédent, jamais la musique posée à la main |
| `src/lib/studio/editor/duck.ts` | `dialogueDuck` : la piste musique (et toute piste audio qui le demande, `duckUnderDialogue`) baisse de 6 dB sous les clips de la piste dialogue, avec les constantes de `mix.ts` ; appliqué dans `EditorAudio.start`, donc aperçu = export |

Pièges :

- **Un cue ne connaît pas de secondes.** Ne pas stocker de durée : elle vient
  des plans, résolue au moment d'en avoir besoin.
- Un projet ancien qui n'a que `withScore` (sans `score`) garde l'ancien morceau
  unique : `scoreCues` renvoie `undefined` pour lui.
- `score_propose` est une commande partagée : présente dans les **deux** listes
  `generate_handler!`.
- Le ducking du montage ne passe pas dans l'export FCPXML/xmeml (ADR-0031) :
  suivi à faire, en images-clés de volume.

## Procédure de synchronisation upstream (voir aussi `.github/workflows/upstream-sync.yml`)

> **Remplacée le 2026-09-02 par [ADR-0040](docs/adr/0040-upstream-is-a-source-of-patches-not-a-merge-base.md).**
> Le fork ne fusionne plus upstream : il le lit et cherry-picke. `upstream-sync.yml` ouvre désormais
> une issue « Upstream digest » listant les commits upstream non lus depuis le marqueur
> `.github/upstream-reviewed` ; on avance le marqueur quand on a lu. La procédure ci-dessous décrit
> l'ancien flux par PR de fusion et n'est conservée que pour l'historique.

1. `git fetch upstream`
2. Brancher `sync/upstream-<date>` depuis `main`, `git merge upstream/main`.
3. Conflits attendus sur les fichiers listés « modifiés » ci-dessus (surtout `tauri.conf.json`, `lib.rs`,
   `os_accounts.rs`, scripts de build). Résoudre en gardant la logique fork (module `carpe_diem/`, branding).
4. CI verte (`pnpm check`, `typecheck`, `test`, `test:rust`, `test:june-api`) → PR → merge.

## Release packaging addendum (2026-09-14)

macOS Intel releases use the native `macos-15-intel` runner. Cross-compiling
Rust on ARM left the bundled Python and native Hermes extensions on ARM;
the draft v1.63.0 Intel DMG exposed this during artifact inspection.
The release workflow now rejects a mismatched host and checks every bundled
Mach-O runtime file with `lipo -verify_arch` before signing. Keep these gates
when merging upstream workflow changes. The original v1.63.0 tag is immutable;
the corrected workflow rebuilds that tag through `workflow_dispatch` before
the draft is published.

## La charte graphique (2026-09-19)

Les trois surfaces (site, desktop, mobile) partagent enfin une charte, dérivée
du système « Roman Editorial Luxe » de Carpe Diem et corrigée là où il échoue.
Décision : [ADR-0052](docs/adr/0052-the-surfaces-share-primitives-not-a-stylesheet.md).
Charte : [docs/design/charte.md](docs/design/charte.md).

### Fichiers ajoutés

- `packages/design/primitives.css` (+ `package.json`, `README.md`) — les valeurs
  partagées, paquet du workspace `@subrosa/design`. Aucune étape de build.
- `docs/design/charte.md` — la charte, avec la note attribuée au système d'origine
  et le détail de chaque correction.
- `public/fonts/` — Inter, Cormorant Garamond et JetBrains Mono, sous-ensembles
  latins, licences OFL à côté.
- `public/ambient/chat-ambient.mp4` (411 Ko) + `.jpg` — la boucle du chat mobile,
  **étalonnée à l'encodage** : un voile d'encre chaude mesuré sur la bande haute
  (le clip est clair en haut, sombre en bas ; le texte blanc y tombait à 1,7:1),
  nul en dessous de la moitié pour ne pas aplatir la profondeur de l'eau. Cuit
  dans l'asset plutôt qu'empilé en CSS : une couche au lieu de trois, pas de
  banding sur un grand dégradé, et le poster correspond exactement à la vidéo.
  Le voile a été calculé **en espace gamma** — ffmpeg compose là, pas en lumière
  linéaire, et un calcul linéaire sur-assombrit largement.
- `src/components/mobile/ChatAmbient.tsx`
- `src/test/contrast.test.ts`, `src/test/motion-tokens.test.ts`,
  `src/test/chat-ambient-theme.test.ts` — les portes.

### Fichiers upstream modifiés

- `src/styles/tokens.css` — importe les primitives ; fonds recalés sur crème et
  encre ; **nouveau `--brand-ink`** (l'accent poussé jusqu'à porter du texte,
  dérivé de `--brand`) ; `--warm-strong` en devient un alias ; tokens d'état
  (`--warning` et `--info` n'existaient pas, alors que `app.css` lisait déjà
  `--warning` trois fois) ; courbes de motion retendues. Le bloc
  `[data-theme="dark"]` porte un second sélecteur,
  `.mobile-chat[data-ambient="true"]`.
- `src/styles/fonts.css` — les trois familles remplacées.
- `src/lib/brand.ts` — `gold` (#c9973f) en tête et par défaut ; l'invariant des
  préréglages n'est plus « contraste sur blanc » mais la recette `--brand-ink`,
  vérifiée par test.
- `src/lib/motion.ts` — deux courbes retendues, verrouillées par test.
- `index.html` — `user-scalable=no` retiré, `interactive-widget` ajouté, deux
  `theme-color`, table d'accents et rideau de démarrage réalignés.
- `src/styles/{app,mobile,hud,agent-hud,meeting-hud}.css`, `src/app/mobile/nav.ts`,
  `src/components/mobile/screens/AgentScreen.tsx`,
  `src/components/agent/AgentWorkspace.tsx`, `src/hud.ts`,
  `src-tauri/src/meeting_hud.rs`.
- `website/src/style.css`, `website/index.html`, `pnpm-workspace.yaml`.

### Pièges

- **Cinq copies de la valeur d'accent** : `tokens.css` (le `@property` et le
  `:root`), le bootstrap pré-paint d'`index.html`, `brand.ts`, et les trois
  feuilles de HUD. Aucune ne peut lire les autres (fenêtres séparées, script
  avant le bundle).
- **Une sixième copie de la courbe `--ease-out`, en Rust** :
  `meeting_hud.rs` la passe à Core Animation en flottants nus, parce que le
  cadre de la fenêtre tourne en natif pendant que son contenu bouge en CSS.
  `motion-tokens.test.ts` la verrouille.
- **Un token dérivé ne se recalcule pas dans un sous-arbre.** Une propriété
  personnalisée est calculée sur l'élément qui la déclare : `--brand-tint`,
  déclarée sur `:root` à partir de `--card`, garde sa valeur claire dans un
  sous-arbre qui a redéfini `--card`. Quatre tokens sont concernés, redéclarés
  dans le bloc ambiant de `mobile.css` ; `chat-ambient-theme.test.ts` échoue si
  un cinquième apparaît.
- **`color` est hérité, pas lu.** Redéfinir `--foreground` dans un sous-arbre ne
  change pas la couleur d'un texte qui l'a héritée de `body`. Le bloc ambiant
  redit `color: var(--foreground)` pour cette raison.
- **Les chiffres tabulaires ne sont plus gratuits.** Inter est proportionnelle
  par défaut, l'ancienne famille était tabulaire. Tout ce qui défile ou
  s'aligne déclare déjà `tabular-nums` (plus de 50 sites) — vérifié, rien à
  reprendre, mais une nouvelle surface numérique doit le déclarer.
- Les trois `.woff2` sous licence commerciale sortent de l'arbre mais **restent
  dans l'historique git** ; la réécriture n'a pas été faite.


## Partager une note, et lire ses notes dans un navigateur (2026-09-19, ADR-0053)

Deux portes, un seul déchiffreur, sur l'origine du compte. Rien de tout cela ne
touche `june-api/` (ADR-0027) ni upstream : le partage vit dans
`subrosa-cloud/`, `src-tauri/src/account/` et `website/`.

**Serveur** (`subrosa-cloud/`)

- `migrations/0005_shares.sql` : `shares` (échéance **NOT NULL**) et
  `share_blobs` (unique sur `(account_id, blob_id)` — l'exclusivité est une
  contrainte, pas un espoir : le service ne peut pas lire les manifestes qui
  lui diraient qui d'autre utilise un blob).
- `crates/domain` : `Share`, `SharePreview`. `crates/persistence` :
  `create_share`, `shares`, `revoke_share`, `share_preview`, `share_blob`,
  `release_shares`. `crates/services` : `NewShare`, bornes d'échéance
  (1 minute à 30 jours), `MAX_LIVE_SHARES`.
- `crates/api` : `POST|GET /api/v1/shares`, `DELETE /api/v1/shares/{id}`, et
  les **deux seules routes sans session** du service,
  `GET /api/v1/shares/{id}/preview` et `/blobs/{position}`. La lecture se fait
  **par position**, jamais par id de blob.
- `release_shares` est appelé par `maintain()` : c'est la ramasse-miettes que
  `subrosa-cloud/README.md:79` annonçait comme absente, et la raison pour
  laquelle un partage peut coûter du quota.

**Rate-limit derrière l'ingress (prérequis, pas un bonus)**

- `config` gagne `trusted_proxies`, `api::client_address` ne croit
  `X-Forwarded-For` que depuis une adresse nommée. Sans ça, tout le trafic
  tombait dans un seul seau (`crates/api/src/lib.rs:111-120` avant), ce qui
  n'est visible qu'à charge réelle — et les nouvelles routes publiques y
  exposaient l'ouverture.
- ⚠️ **Piège de déploiement** : `deploy/vps/bootstrap.py` régénère
  `runtime.toml` à chaque `stack.py start`. Le réglage est donc rendu depuis
  `PROXY_TRUSTED_ADDRESSES` de `stack.env` (la même adresse que Keycloak), pas
  saisi à la main dans le conteneur. `test_bootstrap.py` échoue si le rendu
  l'oublie.
- Corrigé au passage : l'allowlist `return_to` de `crates/services`
  (constante `RETURN_TO`) ignorait `/account/security`, donc le lien « se
  reconnecter » sous le formulaire de **suppression de compte** répondait 400.

**App** (`src-tauri/`)

- `src/account/shares.rs` : clé fraîche par partage, AAD
  `subrosa:share:v1:{share_id}:{position}`, téléversement par la route blob
  ordinaire puis `POST /api/v1/shares`. `migrations/024_shares.sql` garde le
  **titre en local** — le service ne sait pas ce qu'il détient, donc une liste
  de liens serait une liste d'identifiants ; un lien fait sur un autre appareil
  s'affiche sans titre, et c'est le coût assumé.
- Trois commandes partagées (`account_share_note`, `account_shares`,
  `account_revoke_share`) dans les **deux** `generate_handler!`.
- `ShareNoteDialog.tsx` + `useCanShare.ts` : un partage demande un compte, pas
  la synchronisation et pas le coffre ouvert — la clé d'un partage n'a rien à
  voir avec la clé de coffre.

**Site** (`website/`)

- `src/pages/share.tsx` (`/s/{id}#k=…`) et `src/pages/library.tsx`
  (`/account/library`, lecture seule) partagent `lib/vault.ts` et
  `lib/markdown.tsx`.
- `lib/markdown.tsx` est **volontairement distinct** de
  `src/lib/simple-markdown.tsx` : ce dernier route chaque lien par une commande
  Rust (aucun webview n'honore `target="_blank"`), rend les blocs `subrosa:*`
  et importe les icônes de l'app. Partager le composant serait la couche
  sémantique unique qu'ADR-0052 refuse. (Au passage : la faille « `href` non
  filtré » de `audit-securite.html` est corrigée depuis — `safeExternalHref`
  est en place.)
- Le vhost pose déjà `no-referrer` et une CSP `default-src 'self'` : les deux
  choses dont une clé en fragment a besoin.

**Non fait, et pourquoi** : partager un **fichier** (enregistrement, film). Le
serveur l'accepte déjà (jusqu'à 2049 positions), mais un téléversement de
plusieurs centaines de Mo doit être une **ligne durable** (ADR-0018), pas une
commande qui tourne deux minutes. Cette ligne n'est pas écrite.


## Le coursier : un lien confié à l'appareil qui sait le lire (2026-09-20, ADR-0054)

Le téléphone ne peut pas lire une page de plateforme (`ingest/extractor.rs` est
`#![cfg(desktop)]`). On ne déplace pas l'extracteur, **on déplace le travail**.

- **Dixième `kind`** : `subrosa-cloud/migrations/0006_errands.sql` reprend la
  contrainte `revisions_kind_check` (nom réel en base, vérifié) et
  `crates/domain` ajoute `"errand"` à `KINDS`. Le serveur doit partir **avant**
  les apps, sinon le push est refusé comme kind inconnu.
- **App** : `src-tauri/migrations/025_errands.sql` (`account_errands` synchronisée,
  `account_errand_runs` **jamais** synchronisée), entrée dans `TABLES` de
  `account/sync.rs`, module `src-tauri/src/errands/`, appel dans
  `background::sweep` **après** `ingest::resume_unfinished` (la file d'import
  finit le travail, la passe des courses ne fait que le constater).
- **5 commandes partagées** dans les deux `generate_handler!`.
- **Site/UI** : `ImportLinkBar` propose « Envoyer à <appareil> » quand le lien
  est refusé ici et qu'un autre appareil existe ; `ImportSettingsSection` porte
  l'interrupteur, à côté de celui de l'extracteur et éteint par défaut.

⚠️ **Le piège central, à ne pas « corriger »** : `account/sync.rs::apply()`
aplatit tout état entrant (`agent_tasks` → `completed`, `ingests` → `done`) —
c'est la règle « l'état reçu est de l'histoire » d'ADR-0049. `account_errands`
en est **délibérément absente**, et un commentaire à cet endroit le dit. Ce qui
tient l'exception : la course nomme un appareil, la machine doit avoir accepté,
le registre local `account_errand_runs` la rend à usage unique, et elle périme
à 7 jours.

⚠️ **Pourquoi un drapeau synchronisé ne suffirait pas** : une ligne peut
légitimement revenir à `requested` (révision ancienne arrivée tard, conflit
résolu dans l'autre sens, bibliothèque restaurée). Chacun de ces cas
rachèterait la même transcription. D'où un registre **local**, écrit **avant**
tout travail payant. Le test
`a_second_sweep_cannot_buy_the_same_import_again` est le garde.

**Non fait, et pourquoi** : le chaînage global du journal, que le plan plaçait
ici. La forme naïve est fausse pour ce produit — deux appareils qui écrivent en
même temps se chaîneraient chacun sur une tête différente, donc **toute**
écriture concurrente deviendrait un conflit. Détecter une rétention demande des
compteurs par appareil et une détection de trous, c'est un chantier à part. Le
rejeu d'une *course* est fermé par le registre ci-dessus.

## Le traitement d'une note se voit, et va plus vite (2026-09-22, v1.71.0)

Une note restait des minutes en « Transcribing audio » sans un chiffre : on ne
savait pas si l'app avançait ou si elle était plantée. Deux causes superposées.

**1. Chaque requête dormait vingt secondes.** `carpe_diem/sidecar.rs::ensure_ready_for_request`
(desktop) testait la disponibilité du backend en lisant `JUNE_API_URL` dans
l'environnement. `c04da108` (2026-09-02) a déplacé la session en mémoire
(`carpe_diem/local_session.rs`) et n'écrit plus cette variable : la sonde était
fausse pour toujours dès qu'une clé était configurée, et la boucle brûlait tout
`REQUEST_START_TIMEOUT` avant **chaque** requête. Mesuré sur le log sidecar du
2026-09-21 : 114 écarts sur 114 entre 23,9 s et 28,1 s, 47 min pour 56 min
d'audio. Correctif : `june_api::backend_url_published()` (desktop) est **le**
résolveur, et le garde le consulte. Garde-fous :
`src-tauri/tests/backend_readiness_guard.rs` (balayage de source : seul
`june_api.rs` lit l'adresse dans l'environnement, et le garde passe par le
résolveur) + `local_session::tests::the_request_guard_probe_sees_a_published_session`.
Réserve non levée : un run du 2026-09-09, postérieur à `c04da108`, ne montre
aucune attente ; la mesure avant/après sur un vrai enregistrement reste à faire.

Effets de bord traités dans le même geste : le nettoyage ASR **par tour**
(`transcribe_one_turn_job`) est retiré — il était injoignable depuis le
2026-09-02 (il expirait derrière le garde) et l'aurait redevenu à raison d'un
appel LLM par tour ; le passage au niveau note garde son budget de 5 s,
désormais réel. `DEFAULT_TURN_TRANSCRIPTION_CONCURRENCY` 2 → 4.

**2. Rien ne franchissait l'IPC.** `domain/processing_progress.rs` (ajouté) tient
en mémoire, par note, la phase (`preparing` → `detectingTurns` →
`transcribing` → `composing`), un compte honnête (chunks sur le chemin micro
seul, tours sur le multi-sources, en partant des tours déjà en cache) et deux
horodatages. **Aucun événement** : `domain::processing` ne référence pas
`tauri::` (ses tests l'appellent sans app), donc la progression sort comme
`queued_recordings`, par `NoteDto` à la couche commande, lue par le poll d'une
seconde. Les champs vivants sont groupés dans `NoteDto::live`
(`LiveNoteFields`, `#[serde(flatten)]` : sur le fil ce sont
`processingProgress` et `processingStalled`), remplis par
`processing_progress::fill_live_fields` aux trois sites qui remettaient
`queued_recordings`.

**3. Arrêter, reprendre.** `note_processing.rs` (ajouté) porte la commande
partagée `cancel_processing` (dans les **deux** `generate_handler!`) et
`settle_failed_run`, que les trois `tokio::spawn` de `commands.rs` appellent :
une erreur `processing_cancelled` pose `ProcessingStatus::Stopped`, pas
`Failed` — sinon le sweep mobile relancerait ce que l'utilisateur vient
d'arrêter. L'arrêt est coopératif entre deux chunks ou deux tours (ce qui est en
vol se termine et est gardé, c'est déjà payé) et immédiat pendant la génération
(`unless_stopped`, un `select!` contre le `Notify` du run). La file
(`processing_queue::stop_pending`) écarte aussi les prises en attente, par une
marque de séquence et non un drapeau. `processingStalled` (statut « en cours »,
rien ne tourne ici, rien en file) remplace le spinner éternel par une invitation
à reprendre — le desktop n'a pas de sweep.

### Fichiers ajoutés

`src-tauri/src/domain/{processing_progress.rs, processing_tests.rs}`,
`src-tauri/src/note_processing.rs`, `src-tauri/tests/backend_readiness_guard.rs`,
`src/components/note-editor/{ProcessingProgressIndicator.tsx, ProcessingResumeNotice.tsx}`,
`src/lib/note-processing.ts`, `src/test/note-processing-progress.test.tsx`.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/domain/processing.rs` | Module `tests` (≈1500 lignes) + 3 helpers `#[cfg(test)]` déplacés dans `processing_tests.rs` par `#[path]` ; `ProgressClaim` à chaque entrée ; phases, total et compte ; points d'arrêt ; `unless_stopped` ; nettoyage ASR par tour retiré ; concurrence 4 | Réappliquer l'extraction d'abord (déplacement pur), puis l'instrumentation |
| `src-tauri/src/domain/processing_queue.rs` | `is_enqueued`, `stop_pending`, `ProcessingTicket::stopped` (marque de séquence) | Réappliquer |
| `src-tauri/src/domain/types.rs` | `ProcessingStatus::Stopped`, `ProcessingPhase`, `ProcessingProgressDto`, `LiveNoteFields`, `NoteDto::live` | Réappliquer |
| `src-tauri/src/commands.rs` | `fill_live_fields` aux 3 sites, `settle_failed_run` aux 3 spawns, sortie anticipée si `ticket.stopped()` | Réappliquer |
| `src-tauri/src/carpe_diem/sidecar.rs`, `src-tauri/src/june_api.rs` | Garde de disponibilité branché sur `backend_url_published` | Fork-only, réappliquer |
| `src/components/note-editor/NoteEditor.tsx` | Indicateur extrait ; montage de `ProcessingResumeNotice` ; libellés via `t()` | Réappliquer |
| `src/components/notes-list/NotesList.tsx` | `statusLabel` via `t()` (ne l'était pas) + `Stopped` | Réappliquer |
| `src/app/state/app-state.ts` | `mergeProcessingProgress` dans `mergeNoteUpdate` ; `stopped` terminal | Réappliquer |

### Pièges

- ⚠️ **Le ratchet de taille.** `processing.rs`, `commands.rs`,
  `repositories.rs` et `tauri.ts` étaient à une ligne de leur plafond. Toute
  logique neuve va dans un module neuf ; `repositories.rs` et `commands.rs`
  sont restés à somme nulle ; `processing.rs` passe de 3936 à 2501 grâce à
  l'extraction des tests (entrée abaissée d'autant).
- ⚠️ **Une sonde de disponibilité doit interroger le résolveur**, jamais
  re-dériver sa réponse. C'est toute la leçon du garde de 20 s.
- ⚠️ **Le chemin micro seul ne garde rien d'une transcription arrêtée** : il ne
  persiste qu'à la fin et n'a pas de cache par chunk, donc « Reprendre » refait
  les chunks. Le multi-sources, lui, réutilise les tours déjà transcrits.
- ⚠️ **`Stopped` et les versions antérieures** : `From<&str>` retombe sur
  `Draft` pour un statut inconnu (sûr : un brouillon qui a encore son audio), et
  `account/sync.rs` aplatit en `ready` comme pour `failed`.

**Non fait, et pourquoi** : la concurrence des chunks du chemin micro seul (par
vagues, avec un contexte d'une vague en retard) est un vrai arbitrage
qualité/vitesse qui mérite son ADR — et une mesure *après* le correctif du
garde, qui suffira peut-être. L'extraction des WAV par tour hors du thread
async, le subscriber `tracing` de production (tous les `tracing::` du shell
sont aujourd'hui des no-ops) et le point ambiant « notes » de la tab bar mobile
restent à faire.

## Les réflexes : trier ce qu'une recherche a trouvé (2026-09-27, ADR-0064)

Carpe Diem sert un modèle de décision (Jev) sur `POST /v1/decisions` : un
`state`, des questions typées (`noul`, `choice`, `score`), une réponse
probabilisée par question, en une passe d'environ une seconde. Premier usage :
le **tri de pertinence** des recherches.

- **`src-tauri/src/reflex/`** : `question.rs` (schéma vérifié en direct :
  `criteria` est un **objet** pour `choice`, un **tableau** pour `score` ; la
  doc Carpe Diem ne documente que `noul`), `client.rs` (appel direct à la base
  **catalogue** `/v1`, jamais `/router` ; timeout 8 s ; disjoncteur 3 échecs →
  10 min ; ligne au registre des sorties), `screen.rs` (`KEEP_AT` 0,3,
  `NOTHING_BELOW` 0,25, tirés de 60 jugements mesurés), `mod.rs` (réglage
  `reflex.json`, `enabled` vrai par défaut, commandes `reflex_settings` /
  `set_reflex_settings` dans **les deux** listes).
- **Ask your notes** (`ask/mod.rs`) : 20 + 20 candidats fusionnés en 24, triés,
  8 gardés au plus ; « Nothing in your notes answers this. » sans appel au
  modèle quand rien ne passe ; `AskAnswer.screened` liste ce qui n'a été
  envoyé qu'au tri (panneau : `sentLabel`, `ownAnswer`).
- **`search_notes` d'agent-lite** passe par `ask::agent_note_search` :
  l'ancienne liste (résumés longs compris) + passages en OU + sens, fusionnés
  puis triés.
- **Rappel mémoire** (`memory/recall.rs`) : `memories_fts` en OU
  (`db/repositories/memories.rs`) au lieu du `LIKE` sur la phrase entière,
  puis tri.
- **Interface** : `ReflexCard` dans Réglages › Confidentialité (partagé
  desktop et mobile), qui dit que ces requêtes quittent l'enclave, anonymisées.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | `pub mod reflex`, `reflex::setup`, 2 commandes × 2 listes | Réappliquer |
| `src-tauri/src/db/repositories.rs` | `mod memories` ; commentaire de `search_note_context` | Réappliquer |
| `src-tauri/src/agent_lite/mod.rs` | `search_notes` → `ask::agent_note_search` | Réappliquer |

### Pièges

- `/v1/decisions/models` est public et ne prouve rien ; valider avec un vrai
  `POST` (clé `cdm_`). Une étiquette `choice` numérique (« 0 »/« 1 ») est
  refusée par `Question::validate` : le modèle suit le nom de l'option plus que
  sa description.
- `select` compte un candidat sans réponse comme limite (`KEEP_AT`), pas comme
  rejeté ; `examined` ne liste que ce qui a réellement été envoyé.


## Les réflexes, suite : l'agent desktop, les briefs, les références (2026-09-27, ADR-0064 addendum)

- **MCP `june_context`** : `search_meeting_notes` et `search_user_memories`
  appellent d'abord `/v1/notes/search` et `/v1/memories/search` sur le proxy
  local (`call_proxy`), puis retombent sur leur recherche SQLite si l'app ne
  répond pas. Les routes vivent dans `src-tauri/src/hermes_bridge/local_reads.rs`
  (avec `forward_calendar_search`, déplacée : `hermes_bridge.rs` était au
  plafond du cliquet de taille, entrée abaissée à 11723).
- **Briefs** (`moments.rs::brief_context`) → `ask::screened_note_search`
  (plusieurs requêtes, un état, une question de tri) ; 6 extraits au plus.
- **Références d'assistant** (`assistants/references.rs::reference_context`)
  → `reference_candidates` + tri ; sans réflexe, `select_reference_context`
  inchangé.
- **Notice unique** `ReflexNotice` (desktop `App.tsx`, mobile `MobileApp.tsx`,
  sous `RailSwitchBanner`) ; `noticeSeen` dans `reflex.json` ;
  `set_reflex_settings` prend un changement partiel (`ReflexSettingsChange`).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/hermes_bridge.rs` | `mod local_reads` ; 2 routes ; calendrier déplacé | Réappliquer |
| `src-tauri/src/hermes/june_context_mcp.py` | `search_through_app` avant SQLite | Réappliquer |
| `src/app/App.tsx` | `<ReflexNotice />` | Réappliquer |

## La mémoire se tient à jour seule (2026-09-27, ADR-0065)

- **Filtre** (`memory/extract.rs::extraction_due`) : un réflexe `noul` sur le
  dernier message à chaque tour (seuil 0,5) ; la cadence 1 tour sur 3 sans
  réponse. Le desktop (`src/lib/memory.ts`) appelle `memory_extract` à chaque
  tour avec `turns` ; la cadence n'y est plus dupliquée.
- **Consolidation** (`memory/consolidate.rs`) : voisins par sens + mots, deux
  `choice` par candidat (`new`/`same`/`replacement`, puis le fait visé, dont
  le texte est l'étiquette) ; à 0,8 ou plus, remplacement sur place
  (`update_memory`) ou doublon écarté.
- **Journal** (`reflex/journal.rs`, migration 035, **local**, jamais
  synchronisé : `memories` a une liste de colonnes fermée) ; commandes
  `reflex_journal` / `reflex_undo` dans les deux listes ; annulation en
  compare-and-set. Interface : `ReflexJournalCard` (desktop, Réglages ›
  Mémoire) et `ReflexJournalGroup` (écran Mémoire du téléphone).
- **Mémoire par tour sur mobile** (`memory::prompt_block_for_turn`) : bloc
  statique tant que tout tient en 20 ; au-delà, 8 essentiels + 12 rappelés et
  triés, budget 2,5 s.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | 2 commandes × 2 listes | Réappliquer |
| `src-tauri/src/db/migrations.rs` | Migration 035 | Réappliquer |
| `src/lib/tauri.ts` | `memoryExtract(messages, turns?)` | Réappliquer |


## La clé née du compte, et les crédits par carte (2026-09-30, ADR-0069, v1.79.0, correctif v1.79.2)

- **Clé d'appareil** (`carpe_diem/issued.rs`, `account/carpe_diem_link.rs`) : une
  paire P-256 par tentative, en mémoire seulement ; le service de comptes signe une
  assertion de 120 s liée à son empreinte (`POST /api/v1/carpe-diem/assertion`,
  session native récente) ; l'app la présente à Carpe Diem avec une preuve DPoP et
  reçoit la clé sur cette connexion. Stockée avec `origin: issued` + `key_id`, jamais
  partagée au coffre, révoquée à la déconnexion, à la révocation de l'appareil et à
  la suppression du compte (outbox côté service, migration cloud 0009).
- **Contrat** : `docs/carpe-diem-partner-contract.md` (copie de
  `docs/partner-integration.md` chez Carpe Diem : modifier les deux ou aucun).
  Tests live croisés : `carpe_diem/issued_live_tests.rs`.
- **Compte Carpe Diem supprimé** (Carpe Diem #461, 2026-10-10) : `410 ACCOUNT_CLOSED`
  devient `carpe_diem_account_closed` (app) ou `AccountClosedError` (site). L'écran
  dit que les crédits sont perdus, ne réessaie jamais seul, et seul le bouton
  « Open a new, empty account » envoie `{"reactivate": true}`. `403 ASSERTION_REVOKED`
  reçoit une seule nouvelle assertion, après la seconde de coupure.
- **Recharge par carte** (`carpe_diem/billing.rs`, `AddCreditsDialog.tsx`) : Carpe
  Diem est le marchand ; ticket, page `/pay` dans le navigateur, sondage du solde.
  Le lien n'apparaît que via `lib/store-policy.ts` (boutique × `blockedCountries`) :
  **aucun bouton d'achat sur iPhone** tant que Carpe Diem ne vend pas aux États-Unis.
  `storefront.rs` : vitrine StoreKit (iOS), installateur (Android, `SubRosaPlugin.kt`).
- Tout ce qui est nouveau se cache tant que `/partner/capabilities` ne l'annonce pas.
  Le site du compte garde l'onglet Recharger en USDC tant que la build n'a pas
  `VITE_CARD_TOPUP=1`.
- **Tout lien vers un achat** (tableau de bord Carpe Diem compris, où une clé se
  finance) passe par `usePurchaseLinksAllowed()` : accueil du téléphone, porte de
  clé, « Obtenir une clé », « Ajoutez des fonds » (v1.79.2). Un nouveau lien
  d'achat qui ne la consulte pas est un refus App Store en puissance.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | 9 commandes × 2 listes, `mod storefront` | Réappliquer |
| `src-tauri/src/db/migrations.rs` | `replay` tolère un `ADD COLUMN` déjà appliqué (course au démarrage) | Réappliquer |
| `src-tauri/Cargo.toml` | `p256` (features `ecdsa`, `jwk`) | Réappliquer |
| `src/app/App.tsx` | `handleTopUp` ouvre la feuille « Ajouter des crédits » | Réappliquer |
| `src/components/note-editor/NoteEditor.tsx`, `NoteFailureBanner.tsx` | Recharge passée par la politique de boutique | Réappliquer |
| `src/components/onboarding/steps/KeyStep.tsx` | « Créer mon compte avec mon email » d'abord | Réappliquer |

## Les références vidéo dans le contrat de chaque modèle (2026-10-01, v1.79.1)

- **Kling R2V** (`src/lib/studio/kling.ts`) : ne lit jamais `reference_image_urls`.
  Les références partent en `elements` (`@Element1`, angles d'un même sujet
  regroupés) et `scene_image_urls` (`@Image1`) selon `klingLayout`. Une liste sans
  rôle (Studio libre) remplit les 4 éléments puis les 4 scènes. Le compilateur de
  films écrit les rôles par artefact dans le paramètre `referenceRoles` du nœud
  vidéo. Kling V3 R2V exige en plus `image_url` (`requiresOpeningFrame`).
- **Mentions** : `referenceMentions` (seedance.ts) est la seule source pour le
  prompt automatique, les puces du canevas et la réécriture IA, qui reçoit
  `context.references` (prompt `studio-rewrite-v3`).
- **Plafonds mesurés** : `MEASURED_REFERENCE_CAPS` (gemini-omni-flash 3, etc.).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/hermes/june_media_mcp.py` | Image Kling R2V envoyée en élément (+ `image_url` sur V3) | Réappliquer |

## La retouche : un éditeur d'image plein cadre (2026-10-02, ADR-0070, v1.80.0)

- **Onglet Studio « Retouche »** (`src/components/studio/retouch/`), écran
  téléphone poussé sur l'onglet Studio (`RetouchScreen`, route `studio-retouch`).
  Les deux coquilles partagent `RetouchWorkspace` et le moteur
  `src/lib/studio/retouch/` (requête, lignée, zone, file, session).
- **Toujours `/image/multi-edit`** : seul à accepter `resolution` et `quality`.
  Le plafond `MULTI_EDIT_OPERATOR_CAP = 3` (source comprise) est celui de
  l'opérateur, pas du catalogue : le relever quand Carpe Diem suivra.
- **Lignée** : champ `edit` sur `StudioArtifact`, jamais `parentId`
  (`chain.ts`). Le job porte la lignée dans `media_jobs.client_context`, rendu
  au webview par `MediaJobView` (jobs.rs) sans toucher `MediaJobDto`.
- **Zone** : recadrage + masque PNG dans `media_jobs.composite`, recollés par
  `carpe_diem/zone.rs` dans `deliver()` avant l'enregistrement.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/db/migrations.rs` | Colonnes `media_jobs.client_context` et `composite` | Réappliquer |
| `src/app/mobile/MobileApp.tsx` | Route `studio-retouch`, écoute `OPEN_RETOUCH_EVENT`, bord gauche laissé aux surfaces `data-no-edge-swipe` | Réappliquer |
| `src/lib/platform.ts` | `isPrimaryShiftShortcut` (rétablir) | Réappliquer |
| `src/styles/tokens.css` | `--retouch-stage-h` | Réappliquer |

**Sur téléphone (passe 2)** : le mode « Modifier » du panneau Image devient
« Retoucher » (`RetouchLauncher` : Photothèque, Appareil photo, Studio) et
remplace l'ancienne édition en une fois ; barre au pouce (micro par la dictée
mobile, `RETOUCH_PRESETS`, modèle et essais dans les réglages) ; zoom au
pincement et au double-tap (`retouch/view.ts`) ; « Enregistrer dans Photos » et
« Partager » (`share_file`, iOS et Android) ; la notification d'une retouche
ouvre sa session (`subrosa://studio?root=…&retouch=…`). Le recollage natif lit
l'orientation EXIF du parent (photo d'appareil).

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/destinations.rs`, `src/lib/destinations.ts` | Adresse `studio?root=&retouch=` | Réappliquer |
| `src/app/App.tsx` | Destination retouche : préférences + onglet Retouche | Réappliquer |
| `src-tauri/src/lib.rs` | `share_ios::share_file`, `android_exports::share_file` (liste mobile) | Réappliquer |

### Pièges

- Les erreurs de valeur (ratio, résolution) arrivent au **retrieve**, pas à la
  mise en file : n'envoyer que ce que le catalogue liste.
- `repositories.rs` est au plafond du cliquet de taille : la lignée passe par
  `jobs::client_context`, pas par le mapping de ligne.
- Le banc `retouch-lab.html` + `src/dev/retouch-lab.tsx` (exclus via
  `.git/info/exclude`) charge `studio.css` lui-même, comme `main.tsx`.

## Une transcription survit au verrouillage (2026-10-02, ADR-0071, v1.81.0)

Signalé sur iPhone : « si l'écran se verrouille ou si je change d'app, la
retranscription s'arrête et repart à 0 ». Quatre causes, toutes corrigées :

- **Chaque morceau est gardé.** `transcription_chunks` (migration 037)
  enregistre chaque morceau fini (texte ou silence) sous une empreinte de la
  découpe. La boucle vit dans `domain/transcription_checkpoint.rs` (enfant de
  `processing` par `#[path]`). Elle rejoue les morceaux gardés avec le même
  contexte et purge les lignes quand la note est prête.
- **Le balayage de reprise des notes ne tournait jamais.**
  `list_notes_stuck_in_processing` filtrait sur `notes.deleted_at`, une colonne
  qui n'existe pas. Sa sélection vit maintenant dans
  `note_processing::notes_to_resume`, qui saute aussi les notes en file et ne
  reprend seule qu'une note modifiée depuis moins de 24 h (les vieilles notes
  bloquées gardent leur bouton Reprendre, pour ne pas facturer d'office).
- **Une requête coupée par la suspension est redemandée** : l'époque de cycle
  de vie (`ios_background::lifecycle_epoch`) bouge à l'entrée en arrière-plan
  et à `Resumed`.
- **Le système garde le processus** pour une transcription de plus d'un
  morceau (`ios_background::continue_note`) :
  - iOS 26 : `BGContinuedProcessingTask` (`ios_continued.rs`), identifiant
    `xyz.carpediem.subrosa.transcribe.*` ;
  - Android : `ProcessingService` (`dataSync`).

  Le gestionnaire `BGProcessingTask` attend la fin du travail avant de rendre
  la main.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/domain/processing.rs` | Boucle des morceaux déléguée à `chunk_checkpoint`, champ `checkpoint`, purge au succès, retry tenant compte de la suspension | Réappliquer |
| `src-tauri/src/domain/processing_progress.rs` | `resumed`, `overall_fraction`, `standing` | Réappliquer |
| `src-tauri/src/domain/types.rs` | `ProcessingProgressDto.resumed` | Réappliquer |
| `src-tauri/src/commands.rs` | `settle_run` aux deux points d'apparition, `notes_to_resume` dans le balayage | Réappliquer |
| `src-tauri/src/db/repositories.rs` | Requête `list_notes_stuck_in_processing` sans `deleted_at` | Réappliquer |
| `src-tauri/src/db/migrations.rs` | Migration 037 | Réappliquer |
| `src/components/note-editor/ProcessingProgressIndicator.tsx`, `ProcessingResumeNotice.tsx` | « Reprise à la partie N sur M », pause en arrière-plan sur téléphone | Réappliquer |

### Pièges

- **Enregistrer deux fois le même identifiant BGTaskScheduler tue l'app** :
  `ios_continued` numérote ses identifiants et une note n'a qu'une tâche.
- `tests/background_identifiers.rs` lie les identifiants Rust à l'Info.plist
  et à `project.yml`. Régénérer `gen/apple` efface le joker `transcribe.*`.
- L'époque de cycle de vie est locale au thread sous `cfg(test)`, sinon un
  test qui simule une suspension fait réessayer les échecs des autres.
- **Porte humaine Android** : déclarer le type `dataSync` dans la Play Console
  avant la publication sur le Store.
- **À valider sur appareil** (rien de ceci ne se voit en simulateur) : la tâche
  continue d'iOS 26 sur l'écran verrouillé, et la notification de progression
  Android.


## Une suppression propre s'applique, une divergente se revoit (2026-10-02, ADR-0072)

Rapporté avec capture : 79 cartes « supprimé sur un autre appareil » sur le
Mac, et la bannière « service indisponible ». Deux causes distinctes.

- **Les cartes** : `account/sync.rs::apply()` faisait de *toute* pierre tombale
  une carte (même parent = tête locale, même objet absent) ; `resolve_in_store`
  répondait à une carte de suppression par une **nouvelle** pierre tombale
  (enfant de la reçue) que chaque autre appareil recevait comme une nouvelle
  carte ; une reconnexion rejoue tout l'historique (curseur 0), donc l'upsert
  ressuscitait la ligne avant que la pierre tombale ne devienne une carte.
  Désormais : `deletion_is_clean` (enfants sans ligne d'outbox et sans tête
  postérieure à la pierre tombale) → `delete_locally` (même chemin que la
  suppression locale, `delete_note_records` rendu `pub(crate)`) sous
  `applying=1` ; sinon `preserve`. `resolve_in_store` n'enqueue rien quand la
  tête locale **est** la pierre tombale. `settle_clean_deletions` règle les
  cartes héritées à chaque passage. Les fichiers orphelins passent par
  `account_sync_removed_files` (migration 038) et sont retirés par
  `files::remove_queued_files`. Contrat : `docs/accounts-sync-contract.md`
  § résolutions. Tests : section « Remote deletions » de `sync_tests.rs`.
- **La bannière** : Backblaze répondait 403 « download bandwidth or
  transaction (Class B) cap exceeded » sur chaque lecture ; le serveur
  transformait tout échec objet en 503 sans log ; `files::blob` renvoyait
  `sync_blob_request_failed` **avant** d'écrire dans `egress_ledger`, et le
  premier manifeste par `rowid` bloquait les suivants toutes les 5 s. Désormais :
  le journal d'egress est écrit avant le jugement du statut, le code vient du
  statut (`sync_blob_missing` 404, `sync_storage_limited` 403/429/503),
  ces codes sont « isolables » (incident `download`/`upload`, le manifeste
  s'écarte) et `reconcile_issues` les relâche après 10 min
  (`TRANSIENT_FILE_RETRY_MINUTES`). Côté `subrosa-cloud`, le fournisseur de
  stockage distingue `NotFound` (404) et journalise la raison du refus.

⚠️ **Re-merge upstream** : `apply()` et `resolve_in_store` sont des points
chauds de `account/sync.rs` ; un sync upstream qui y réintroduit
`preserve(conn, c)` inconditionnel pour `c.deleted` ramène les 79 cartes.
Le plafond B2 est une action de l'opérateur (Caps & Alerts), pas du code.

## Bibliothèque de workflows et import ComfyUI (2026-10-06, ADR-0075)

- **Bibliothèque** : table `studio_workflows` (migration 040, `studio_workflows.rs`,
  commandes partagées list/save/delete/set_cover + `studio_workflow_export`
  desktop seul, déclaré dans `tests/shared_commands.rs`). `workflow/store.ts`
  garde une API synchrone sur un cache ; `loadWorkflowLibrary` migre
  localStorage une fois et l'onglet Workflows attend ce chargement avant de
  dessiner (sinon il sèmerait « My first workflow » par-dessus la vraie liste).
- **Vue bibliothèque** (`WorkflowLibrary.tsx`) devant le canevas : cartes
  (vignette = dernier vrai résultat via `coverArtifactOf` à la fin d'un run,
  sinon croquis des étapes ; image IA sur demande, payante, masquée dans la
  galerie), modèles intégrés (vignettes embarquées `src/assets/workflow-covers/`),
  import par bouton ou glisser-déposer, export natif versionné.
- **Import ComfyUI** (`workflow/comfy/`) : formats UI et API, table de
  correspondance + heuristique de modèle par mots communs avec l'id du
  catalogue, chaîne de diffusion locale reconstruite en un nœud image,
  rapport traduit / ajusté / laissé de côté / fichiers à fournir avant
  enregistrement. Les notes du fichier deviennent des nœuds Note (et la
  description), ses groupes des cadres (addendum ADR-0075 du 2026-10-17).

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/db/migrations.rs` | Migration `040_studio_workflows.sql` | Réappliquer |
| `src/components/studio/WorkflowStudio.tsx` | Attente du chargement, vue bibliothèque, bouton Bibliothèque au lieu des deux listes déroulantes, couverture en fin de run | Réappliquer |

## Le composer : plusieurs images à partir d'une seule (2026-10-06)

- **Onglet Studio « Composer »** (`src/components/studio/compose/`) et mode
  « Composer » du panneau Image sur téléphone (`RetouchLauncher
  purpose="compose"`, écran poussé `ComposeScreen`, route `studio-compose`).
  Les deux coquilles partagent `ComposeWorkspace` et `src/lib/studio/compose/`
  (packs, plan, jobs).
- **Une image = un job `/image/multi-edit`** construit par `buildEditRequest`
  de la retouche (mêmes faits opérateur), la phrase d'identité en tête. Un
  pack de neuf peut partir en **planche** : un seul job carré, découpé par
  `cutSheetCells` (`bible/sheet.ts`, généralisé ; `cutSheet` de la bible
  passe par lui).
- **Durable (ADR-0018)** : source `compose:<groupe>`, contexte dans
  `client_context` ; `recoverComposeJob` nomme l'image, découpe la planche
  (marqueur local contre une double découpe), range tout dans le dossier de
  galerie créé au lancement, puis acquitte. Branché dans
  `recoverStandaloneImageJob`. Aucune commande Rust nouvelle.
- Pas de lignée `edit` : une composition n'est pas une version de la source
  (sinon elle apparaîtrait dans la session de retouche).

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/app/mobile/MobileApp.tsx`, `src/app/mobile/nav.ts` | Route `studio-compose`, écoute `OPEN_COMPOSE_EVENT` | Réappliquer |


## Le chat desktop : effort de réflexion, Régénérer, Modifier, Archiver (2026-10-07, ADR-0080)

Lot P1-WP2 de la parité (ADR-0078). Tout passe par les primitives réelles du
runtime Hermes épinglé, vérifiées sur une passerelle vivante :

- **Effort de réflexion = alias de modèle** `<id>@reasoning-effort=<niveau>`,
  donné à `session.create` et à `config.set`. Le proxy fournisseur
  (`hermes_bridge/provider_proxy.rs`) retire le suffixe et pose
  `reasoning_effort` avant le sidecar. Proposé seulement si le catalogue porte
  `supportsReasoningEffort`, choix gardé par modèle sur l'appareil
  (`src/lib/reasoning-effort.ts`).
- **Changement de modèle en direct = `config.set … --session`** sur l'id
  runtime (le `command.dispatch` `/model` était refusé en 4018).
- **Régénérer / Modifier = `/undo` puis un nouveau tour**
  (`src/lib/hermes-turn-rewrite*.ts`) ; un message plus ancien se modifie dans
  une branche. « Brancher ici » passe par la même séquence (l'id runtime, puis
  `/undo` sur la branche).
- **Archiver = l'appartenance au dossier « Archive »**, désormais synchronisée
  (`account_session_folders`, migration 043, `account/session_folders.rs`) et
  lue sous les deux ids d'une discussion (`db/repositories/session_folders.rs`).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/components/agent/AgentWorkspace.tsx` | Alias à `session.create`, `withLiveSession`, `switchRuntimeModel`, deps des réécritures, Régénérer et édition en ligne dans `AgentChatTurnRow`, contrôle d'effort ; aides presse-papiers déplacées dans `src/lib/clipboard-images.ts` | Réappliquer |
| `src/lib/hermes-control-plane/methods.ts` | `switchActiveSessionModel` par `config.set`, `dispatchUndoCommand` | Réappliquer |
| `src/lib/hermes-control-plane/compatibility/matrix.ts` | `config.set`, `command.dispatch`, `session.branch`, `reasoningEffortControls` | Réappliquer |
| `src/lib/hermes-adapter.ts`, `hermes-session-usage.ts`, `carpe-diem-text-pricing.ts`, `model-names.ts` | Retirer l'alias de ce qui s'affiche ou se paie | Réappliquer |
| `src-tauri/src/hermes_bridge.rs` | Appel de `apply_reasoning_effort_alias`, `provider_models_body` déplacé dans `provider_proxy.rs` | Réappliquer |
| `src/components/agent/AgentSessionsList.tsx`, `src/components/sidebar/Sidebar.tsx`, `sidebar-context.tsx`, `src/app/App.tsx` | Vue « Discussions archivées », Archiver / Restaurer | Réappliquer |
| `src-tauri/src/db/repositories.rs` | Requêtes des dossiers de discussion déplacées dans `repositories/session_folders.rs` | Réappliquer |

### Pièges

- Rien ne doit lire un modèle venu de Hermes sans `stripReasoningEffortAlias`.
- Le suffixe est long exprès : Hermes « corrige » une valeur `/model` à 90 %
  semblable à un id listé.
- `session.branch` ignore `from_message_id` et démarre la branche sur le modèle
  par défaut du profil ; son id stocké se retrouve parmi les enfants de la
  source.

## Lire, noter et exporter une réponse ; jauge desktop (2026-10-07, ADR-0082)

Lot P1-WP4 de la parité (ADR-0078), desktop et téléphones :

- **Lire à voix haute** (`src/components/chat/ReadAloudButton.tsx`,
  `src/lib/reply-speech.ts`) : le rail `/audio/speech` du récap parlé, découpé
  en morceaux (`src/lib/speakable-text.ts`, partagé avec `note-speech.ts`), une
  seule réponse à la fois, un `<audio>` réel pour les contrôles système.
- **Noter une réponse** (`src/components/chat/RateReply.tsx`,
  `src/lib/reply-ratings.ts`, `src-tauri/src/reply_ratings.rs`, migration 045) :
  gardée sur l'appareil, aucune synchro, seulement dans l'archive.
- **Exporter une conversation** (`src/lib/conversation-export.ts`,
  `src-tauri/src/conversation_export/`) : Markdown écrit par la webview, PDF
  dessiné en Rust avec les polices de base ; enregistrer (desktop) ou partager
  (téléphone).
- **Jauge de contexte desktop** (`ChatReplyExtras.tsx`) et **un seul module
  d'effort** (`src/lib/reasoning-effort.ts`, l'alias desktop compris).
- Régénérer/Modifier : un envoi qui échoue après `/undo` remet le texte dans la
  zone de saisie ; Régénérer est désactivé sur une question avec images ; une
  branche qui ne change pas de modèle le dit.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/components/agent/AgentWorkspace.tsx` | `ReplyExtras` dans la rangée d'actions, `ExportChatItems` dans le menu de session, `DesktopContextGauge` au composer, `rewriteTargetsFor`, deps `restoreDraft`/`notice` | Réappliquer |
| `src/components/settings/PrivacySettingsSection.tsx` | Une phrase : les notes de réponse ne quittent pas l'appareil | Réappliquer |
| `src-tauri/src/note_export.rs`, `src-tauri/src/share_ios.rs` | `safe_file_stem` et `present_file` extraits pour l'export de conversation | Réappliquer |
| `src-tauri/src/archive.rs` | `reply_ratings` dans `ARCHIVED_TABLES` | Réappliquer |

### Pièges

- Le PDF ne couvre que WinAnsi : les emoji disparaissent, une autre écriture
  devient `?`. L'export Markdown garde tout.
- `AndroidExports.shareFile` donnait `image/*` à toute extension inconnue : un
  `.md` est maintenant `text/markdown`.

## Le chat du téléphone : Arrêter, Régénérer, Modifier, Brancher (2026-10-07, ADR-0079)

Commit `7c52cab1`. Agent-lite arrête un tour (`agent_lite/cancel.rs`),
régénère, modifie la dernière question ou branche à un message
(`agent_lite/controls.rs`), porte l'effort de réflexion et une jauge de
contexte ; une branche copie la conversation jusqu'au message choisi
(`ForkCut::Through`).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | `agent_lite_cancel`, `agent_lite_regenerate`, `agent_lite_edit_last`, `agent_lite_edit_branch` dans les deux listes | Réappliquer |
| `src-tauri/src/commands.rs` | `fork_agent_task` passe par `fork_agent_task_until` avec `ForkCut::Through(up_to_message_id)` | Réappliquer |
| `src-tauri/src/domain/types.rs` | `ForkAgentTaskRequest.up_to_message_id` (optionnel, `serde(default)`) | Réappliquer |
| `src-tauri/src/db/repositories.rs` | `mod conversations` devient `pub mod` (pour `ForkCut`) | Réappliquer |
| `src/lib/tauri.ts` | `forkAgentTask` prend `upToMessageId` ; `agentLiteRun` réexporté depuis `agent-lite-controls.ts` | Réappliquer |
| `src-tauri/src/agent_lite/mod.rs` (fork, fichier chaud) | `pub mod cancel`, `pub mod controls`, `reasoning_effort` sur la requête, sortie `cancel::STOPPED`, signal d'arrêt enregistré avec la revendication du tour | Réappliquer |

## Discussions temporaires, partage de conversation, mode protégé (2026-10-07, ADR-0083, ADR-0084)

Commits `adaf5df3` et `ee579566`. `src-tauri/src/temporary_chat.rs` (une
discussion temporaire est une discussion ordinaire que chaque sortie refuse),
`src-tauri/src/protected_mode.rs` (PIN local, garde posée là où les requêtes
sortent), lien de partage d'une conversation et historique de sécurité du
compte (`account::security_events`).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | Modules `protected_mode`, `temporary_chat` ; 5 `temporary_chat_*`, `account_share_conversation`, 6 `protected_mode_*`, `account_security_events` dans les deux listes ; `protected_mode::setup` | Réappliquer |
| `src-tauri/src/commands.rs` | `temporary_chat::sweep_on_open` juste après `run_migrations` dans `repositories()` | Réappliquer |
| `src-tauri/src/db/migrations.rs` | `046_temporary_chats.sql` | Réappliquer |
| `src-tauri/src/db/repositories.rs` | Recherche plein texte des messages et liste des tâches filtrées sur `ephemeral = 0` | Réappliquer |
| `src-tauri/Cargo.toml` | `scrypt` (sans fonctions par défaut) et `subtle` pour le PIN, déjà dans le lockfile | Réappliquer |
| `src-tauri/src/providers/mod.rs` | `generation_model` retombe sur le défaut pour un modèle adulte, `drop_adult_generation_model`, `check_model` dans `set_venice_model`, `filter_chat_models` dans `list_venice_models` | Réappliquer |
| `src-tauri/src/june_api.rs` | `protected_mode::check_chat` (modèle et heures calmes) en tête de `proxy_agent_chat_completions` | Réappliquer |
| `src-tauri/src/hermes_bridge.rs` | `guard::install` au démarrage, `guard::config_block` ajouté à `config.yaml`, refus du mode protégé rendu en 403 (pas 502) par le proxy fournisseur, `pub mod guard` | Réappliquer |
| `src/components/agent/AgentWorkspace.tsx` | `TemporaryChatToggle` et `TemporaryChatBanner`, `useTemporaryChatHold`, pas de titre suggéré, `registerIfTemporary` après l'envoi ; `ConversationShareHost` et `ShareConversationMenuItem` dans `AgentSessionBar` | Réappliquer |
| `src/lib/agent-events.ts` | `dispatchAgentSessionsChanged` retire les discussions temporaires | Réappliquer |
| `src/lib/hermes-adapter.ts` | `listHermesSessions` charge puis balaie les sessions temporaires et les retire des résultats | Réappliquer |
| `src/lib/hermes-control-plane/methods.ts` | `switchActiveSessionModel` devient async et passe d'abord par `guardSessionModel` | Réappliquer |
| `src/components/settings/PrivacySettingsSection.tsx` | Monte `ProtectedModeSection` | Réappliquer ; chemin aussi créé par upstream (`fd54901e`) : add/add |
| `src/components/settings/MemorySettingsSection.tsx` | Interrupteurs désactivés et phrase d'état quand `heldByProtectedMode` | Réappliquer ; chemin aussi créé par upstream (`892fabd5`) : add/add |
| `src-tauri/src/agent_lite/mod.rs` (fork, fichier chaud) | `protected_mode::guard_system_prompt` après le choix du prompt | Réappliquer |

## Les projets : instructions, fichiers, mémoire (2026-10-07, ADR-0085)

Commits `a6291de7` et `ef25f8db`. `src-tauri/src/projects.rs` et
`documents.rs` (texte extrait à côté d'un document joint) ; un projet est un
dossier que ses discussions lisent aux coutures de la mémoire, avec un mode
« mémoire du projet seulement » (`hermes_bridge/project_memory.rs`,
`agent_lite/project.rs`, migration 048).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | Modules `documents`, `projects` ; `document_extract` et 5 `project_*` dans les deux listes | Réappliquer |
| `src-tauri/src/db/migrations.rs` | `048_projects.sql` | Réappliquer |
| `src-tauri/src/db/repositories.rs` | Requêtes des souvenirs déplacées dans `repositories/memories.rs` ; champ `memory_scope`, colonne `scope` lue | Réappliquer |
| `src-tauri/src/domain/types.rs` | `MemoryDto.scope` (optionnel) | Réappliquer |
| `src-tauri/src/hermes_bridge.rs` | `ImportedHermesFile.text_path` (`documents::extract_beside`) ; `project_memory::apply` avant le proxy des complétions | Réappliquer |
| `src-tauri/src/hermes/june_context_mcp.py` | Outil `search_project_files` ; `memory_scope` : la recherche de souvenirs suit la portée du projet | Réappliquer |
| `src/app/App.tsx` | `projectFolderId` dans l'origine d'une discussion ouverte depuis un dossier | Réappliquer |
| `src/components/agent/AgentWorkspace.tsx` | `AgentWorkspaceOrigin.projectFolderId`, contexte du projet joint au premier message (`projectContextForSend`, `withProjectContext`, `projectContextSent`), note de texte extrait sur les pièces jointes | Réappliquer |
| `src/components/folders/FoldersWorkspace.tsx` | Entrée « Project settings » du menu et montage de `ProjectSettingsDialog` | Réappliquer |
| `src/components/folders/ProjectSettingsDialog.tsx` | Créé par le fork (instructions, fichiers, mode mémoire), puis états de chargement, d'échec et de suppression | Garder la version fork ; chemin aussi créé par upstream (`6dfca0b0`, JUN-256, autre dialogue de projet) : add/add à trancher à la main |
| `src/lib/tauri.ts` | `ImportedHermesFile.textPath` | Réappliquer |
| `src-tauri/src/agent_lite/mod.rs` (fork, fichier chaud) | `mod project` : portée mémoire du tour, section du prompt, outil du projet | Réappliquer |

## Canevas, bibliothèque, numérisation, essayage, image affinée (2026-10-08, ADR-0087, ADR-0088)

Lot P4-WP8 de la parité (ADR-0078), desktop et téléphones :

- **Canevas** (`src/components/canvas/`, `src/lib/canvas.ts`,
  `src/lib/canvas-block.ts`) : une note ouverte à côté du chat (vue scindée
  desktop `CanvasHost`, écran pushé sur le téléphone). Le bloc
  `subrosa:canvas` ouvre un brouillon ou propose une version d'un canevas
  existant ; une consigne sous le canevas lance une réécriture `canvas` de
  tout le document (`note_ai`, `note-rewrite-v2`). Rien n'est écrit sans
  « Accepter ». « Demander à Sub Rosa » cite la sélection dans le chat
  (`src/lib/ask-selection.ts`).
- **Tableaux dans les notes** : `@tiptap/extension-table`, cellule limitée à
  un paragraphe, tableaux GFM alignés, convertisseur et corpus d'abord
  (`note-markdown.ts`, `note-markdown.test.ts`), puis « Tableau » dans la
  palette `/`.
- **Bibliothèque** (`src/components/library/LibraryView.tsx`,
  `src/lib/chat-library.ts`, `src-tauri/src/saved_items.rs`, migration 054) :
  réponses, liens et lieux enregistrés (local, archive seulement) et images
  des conversations (galerie, `origin: chat`).
- **Image affinée** (`src-tauri/src/image_refine.rs`, `RefinePanel.tsx`,
  `estimate_image_refine` et `refine_passes` dans `june_media_mcp.py`) et
  **essayage** (`src/lib/studio/try-on.ts`, `TryOnPanel.tsx`, `TryOnCard.tsx`).
- **Numérisation** (`src-tauri/src/scan/`, `native/document-scanner/`,
  `DocumentScanner.kt`) : VisionKit et Vision sur iPhone, ML Kit sur Android ;
  une note par numérisation, le PDF à `scans/<id de note>.pdf`.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/app/App.tsx` | `CanvasHost` autour d'`AgentWorkspace`, vue `library`, écoute de « Demander à Sub Rosa » | Réappliquer |
| `src/components/sidebar/Sidebar.tsx`, `src/app/tab-meta.tsx` | Entrée « Bibliothèque » | Réappliquer |
| `src/components/agent/composer/ComposerEditor.tsx` | Prend la citation en attente | Réappliquer |
| `src/components/note-editor/SelectionToolbar.tsx` | Bouton « Demander à Sub Rosa » | Réappliquer |
| `src/lib/tauri.ts` | `RewriteKind` gagne `canvas` | Réappliquer |
| `src-tauri/src/lib.rs` | Modules et commandes (les deux listes ; `scan::` mobile seulement) | Réappliquer |
| `src-tauri/src/hermes_bridge.rs` | Paragraphes canevas et essayage du SOUL, route `/v1/media/refine`, `generation` sur `/v1/media/save` | Réappliquer |
| `src-tauri/src/hermes/june_media_mcp.py` | `refine_passes`, `estimate_image_refine` | Réappliquer |
| `src-tauri/build.rs`, `gen/apple/project.yml`, `project.pbxproj` | Pont Objective-C du scanner, VisionKit et Vision liés | Réappliquer |

### Pièges

- Le canevas n'est pas une note à part : ne jamais l'écrire depuis l'agent,
  toujours passer par une version proposée.
- `display: contents` sur `.canvas-split` fermé : changer l'arbre autour
  d'`AgentWorkspace` le remonterait et perdrait la conversation en cours.
- Le `shareFile` Android existant n'accepte que `filesDir`, alors que les
  données de l'app sont sous `dataDir` : partager une image Studio sur Android
  peut être refusé (non corrigé ici ; le PDF numérisé a son propre partage).

## Correctifs du lot P4 (2026-10-08, addendum ADR-0088)

- **Partage Android** : `AndroidExports.kt` vérifiait les chemins sous
  `filesDir`, alors que le dossier de données de Tauri sur Android est
  `dataDir` ; toute image Studio et tout export étaient refusés. Les deux côtés
  nomment maintenant les mêmes dossiers sous `dataDir` (`src-tauri/src/shareable.rs`,
  dont un test lit le source Kotlin).
- **Bibliothèque synchronisée** : `saved_items` rejoint le registre de synchro
  (`account/sync_tables.rs`, extrait de `sync.rs` pour le plafond de taille ;
  `account/saved_items.rs`), id dérivé de la clé, conversations temporaires
  exclues. Le PDF d'une numérisation reste local (addendum ADR-0088).
- **Coloration syntaxique** : `lowlight` + `highlight.js` (22 langages, chunk
  chargé à la demande, `src/lib/code-highlight.ts`), décorations dans
  l'éditeur de note (`note-editor/codeHighlight.ts`), blocs de code du chat
  sur les deux shells et aperçu du canevas de code.

| Fichier upstream | Changement | Re-merge |
|---|---|---|
| `src/components/agent/AgentWorkspace.tsx` | `highlightText` déplacé dans `src/lib/highlight-text.tsx` ; bloc de code via `HighlightedCode` | Réappliquer |
| `src/components/note-editor/extensions.ts` | `codeBlock: false` dans StarterKit, `NoteCodeBlock` à la place | Réappliquer |
| `src/lib/simple-markdown.tsx` | Bloc de code via `HighlightedCode`, l'ancien colorieur en repli | Réappliquer |

## Recherche approfondie et mode étude (2026-10-08, ADR-0089)

Commit `b14fe253` (P5-WP9). `src-tauri/src/research/` (un seul moteur Rust
d'étapes durables, export en document), `src-tauri/src/study.rs` (le mode
étude passe par les coutures du prompt, fiches de révision), `docx.rs`.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | Modules `docx`, `research`, `study` ; 8 `research_*`, `note_export_document` et 7 `study_*` dans les deux listes | Réappliquer |
| `src-tauri/src/db/migrations.rs` | `057_research.sql`, `058_study.sql` | Réappliquer |
| `src/components/agent/AgentWorkspace.tsx` | `ComposerModes` dans les actions du composer, `withStudyContext` autour du contenu envoyé (plus deux commentaires reformatés) | Réappliquer |
| `src-tauri/src/agent_lite/mod.rs` (fork, fichier chaud) | `study::prompted` sur le prompt système | Réappliquer |

## Fichiers bureautiques et mode Code (2026-10-08, ADR-0090)

Commit `16019acf` (P5-WP10). `src-tauri/src/deliverables/` (Word, Excel,
PowerPoint écrits par l'app, sur les deux shells) et
`src-tauri/src/code_review.rs` (desktop : relecture des changements depuis un
point de départ enregistré).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | Modules `deliverables`, `code_review` (desktop) ; `deliverable_path` et `deliverable_open` dans les deux listes, 6 `code_review_*` dans la liste desktop seulement | Réappliquer |
| `src-tauri/src/hermes_bridge.rs` | Phrase `make_document` en fin de `JUNE_SOUL_MEDIA_MD`, route `/v1/media/document` vers `deliverables::proxy_route` | Réappliquer |
| `src/components/agent/AgentWorkspace.tsx` | `withStudyContext` devient `withModeContext` ; `CodeModeControls` dans `AgentSessionBar` quand la session a un dossier de travail | Réappliquer |
| `src-tauri/src/agent_lite/mod.rs` (fork, fichier chaud) | `tool_definitions` déplacé dans `agent_lite/tool_defs.rs` ; outil `deliverables::TOOL` | Réappliquer |

## Missions, tâches programmées et brief du jour (2026-10-08, ADR-0091)

Commits `18ead87b` (P5-WP11) et `ec7e4061`. `src-tauri/src/assignments/`
(les missions tournent là où une app est ouverte, sur l'horloge de l'app),
`moments::daily` (brief du jour, suivis), vue « Today » ; le correctif sort les
exécutions de mission des Routines et poste les notifications dans la langue
de l'app (`src-tauri/src/i18n.rs`).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | Modules `assignments`, `i18n` ; 8 `assignment_*`, 7 commandes `moments::daily` (`daily_brief_*`, `follow_*`) et `i18n_set_locale` dans les deux listes ; `assignments::start_clock` et `i18n::setup` au démarrage | Réappliquer |
| `src-tauri/src/db/migrations.rs` | `060_assignments.sql` | Réappliquer |
| `src/app/App.tsx` | Vue `today` (`TodayView`) et destination `today` | Réappliquer |
| `src/components/sidebar/Sidebar.tsx` | `SidebarView` gagne `today`, entrée « Today » | Réappliquer |
| `src/components/routines/RoutinesView.tsx` | Tâches cron des missions et leurs exécutions retirées (`routinesOnly`, `withoutAssignmentRuns`) | Réappliquer |
| `src/lib/hermes-routines.ts` | `assignmentJobIds`, `listAssignmentJobIds`, `routinesOnly`, `withoutAssignmentRuns` | Réappliquer |
| `src/lib/hermes-adapter.ts` | Une session titrée avec l'étiquette de mission prend la source `assignment` et son titre sans l'étiquette | Réappliquer |
| `src/test/routines-view.test.tsx` | Test : les exécutions de mission restent hors des Routines | Réappliquer |

## Connecteurs et skill packs (2026-10-08, ADR-0092)

Commits `279148ac` et `98a8a7c1`. MCP sur les téléphones, catalogue en un
geste, Google et Microsoft, GitHub par device flow, déclencheurs, vues
interactives, skill packs ; un seul runtime de connecteurs sur l'ordinateur
(`hermes_bridge/connectors_mcp.rs`), les outils côté agent-lite dans
`agent_lite/extensions.rs`.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | Modules `connectors`, `skill_packs` ; 14 commandes `connectors::*` (dont `apps` et `calls`), 3 `connector_trigger*`, 4 `skill_pack_*` dans les deux listes ; `connectors::setup` | Réappliquer |
| `src-tauri/src/db/migrations.rs` | `063_connectors.sql`, `064_skill_packs.sql` | Réappliquer |
| `src-tauri/tauri.conf.json` | CSP : `frame-src subrosa-app: http://subrosa-app.localhost` (vues interactives) | Garder la valeur fork |
| `src/components/settings/AppSettings.tsx` | Onglet `connectors` (`ConnectorsSection`) | Réappliquer |
| `src/components/sidebar/Sidebar.tsx` | Entrée « Connectors » dans `SETTINGS_SIDEBAR_GROUPS` et alias de recherche | Réappliquer |
| `src-tauri/src/hermes_bridge.rs` | `connectors_mcp::entry` dans `render_mcp_servers_config`, route `/v1/connectors`, `mod connectors_mcp` | Réappliquer |
| `src/lib/agent-chat-runtime.ts` | `isConnectorApproval` : pas de « Always » pour un outil de connecteur | Réappliquer |
| `src-tauri/src/connectors/{mod,oauth,policy,triggers,github}.rs`, `src/components/settings/ConnectorsSection.tsx`, `src/lib/connectors.ts` | Créés par le fork (catalogue, OAuth, règles par outil, déclencheurs, GitHub) | Garder la version fork ; chemins aussi créés par upstream (`9f5b2b9d` puis Linear, Notion, `approvals`, `store`) : add/add à trancher à la main |
| `src-tauri/src/agent_lite/mod.rs` (fork, fichier chaud) | `mod extensions` (outils, prompt et dispatch des connecteurs et skill packs), `connectors::agent::seal_answer` sur la réponse, `Grant::of` | Réappliquer |

## Navigateur de l'agent, barre de chat, ce que je regarde (2026-10-08, ADR-0094)

Commit `604f7501` (P8-WP14), desktop seulement. `src-tauri/src/agent_browser/`,
`chat_bar.rs` (panneau flottant au raccourci), `screen_awareness.rs` (l'app au
premier plan, sa sélection, une image de sa fenêtre, seulement sur un clic).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | Modules desktop `agent_browser`, `chat_bar`, `screen_awareness` ; 15 commandes dans la liste desktop ; `chat_bar::setup` et `screen_awareness::setup` après la dictée | Réappliquer |
| `src-tauri/tauri.conf.json` | Fenêtre `chat-bar` (transparente, toujours devant, cachée) et capacité `chat-bar` | Réappliquer |
| `vite.config.ts` | Entrée `chat-bar.html` ; `src/chat-bar.tsx` exclu de la couverture | Réappliquer |
| `src-tauri/build.rs` | `ScreenCaptureKit` lié au helper de dictée | Réappliquer |
| `src-tauri/native/mac-dictation-helper/main.swift` | Raccourci de la barre de chat (`setChatBarShortcut`) et capture « ce que je regarde » | Réappliquer |
| `src-tauri/src/agent_hud.rs` | `make_key_panel`, `order_front_as_key` pour la barre de chat | Réappliquer |
| `src-tauri/src/hermes_bridge.rs` | Rendu de la config MCP (`render_mcp_servers_config`, structs `June*McpConfig`) déplacé dans `hermes_bridge/builtin_mcp.rs` ; script du navigateur écrit avec le MCP Studio ; route `/v1/browser/request` | Réappliquer |
| `src/app/App.tsx` | `AgentBrowserIndicator` | Réappliquer |
| `src/components/agent/AgentWorkspace.tsx` | `LookingAtMenuItem` dans le menu des pièces jointes | Réappliquer |
| `src/components/settings/AppSettings.tsx` | `ChatBarShortcutCard` après les raccourcis de dictée, `AgentBrowserSettingsSection` dans l'onglet Agent | Réappliquer |
| `src/components/settings/PrivacySettingsSection.tsx` | `ScreenAwarenessCard` | Réappliquer ; chemin aussi créé par upstream (`fd54901e`) : add/add |

## Widgets, Apple Watch et partage Android (2026-10-08, ADR-0095)

- `src-tauri/gen/apple/Widgets/` (cible `os-june_Widgets`, App Group),
  `Watch/` (cible `os-june_Watch`, app watchOS 10 à cible unique) et
  `WatchWidgets/` (complication, embarquée dans l'app Watch) ; **l'app Watch
  n'est pas une dépendance de `os-june_iOS`** (2026-10-09) : Tauri construit
  avec `-sdk iphoneos` (`iphonesimulator` en dev), ce qui force toutes les
  dépendances sur le SDK iPhone, où le code watchOS ne compile pas (archive
  1.89.0 tombée sur la complication). `ios-release.yml` la construit à part
  (`xcodebuild -target os-june_Watch -sdk watchos -configuration release
  install`, arm64_32 + arm64, non signée) et la pose dans `Sub
  Rosa.app/Watch/` de l'archive avant l'export, qui la signe ; schéma
  partagé `os-june_Watch` pour la lancer depuis Xcode. Ne pas remettre la
  dépendance lors d'une régénération ; `Sources/os-june/Watch/WatchBridge.swift`
  (session WatchConnectivity côté iPhone, classe `SubRosaWatchBridge` appelée
  par Rust). Projet régénéré avec `xcodegen` puis `git checkout
  os-june_iOS/Info.plist` (le plist committé porte
  `ITSAppUsesNonExemptEncryption`, absent de `project.yml`). Compilation
  seule : `xcodebuild -target os-june_Widgets -sdk iphonesimulator
  CODE_SIGNING_ALLOWED=NO` et `-target os-june_Watch -sdk watchsimulator`
  (sans runtime watchOS installé, ajouter `EXCLUDED_SOURCE_FILE_NAMES=Assets.xcassets
  ASSETCATALOG_COMPILER_APPICON_NAME=` : l'actool de Xcode 26 l'exige).
- `src-tauri/src/watch_relay.rs` (question de la montre → conversation
  agent-lite + `watch-requests/<id>.json`, relivré par `background::sweep`),
  `share_inbox.rs` (boîte Android sous `dataDir`, pièces jointes image et
  document, `pending_shared_items` mobile seulement).
- `src-tauri/android/` : `ShareReceiverActivity.kt` (SEND/SEND_MULTIPLE),
  `AskWidgetProvider.kt` + `res/layout/subrosa_widget.xml`,
  `res/xml/subrosa_widget_info.xml`, déclarés dans le manifeste de la
  bibliothèque.
- `ios-release.yml` : trois profils de plus (`IOS_WIDGETS_PROVISION_PROFILE`,
  `IOS_WATCH_PROVISION_PROFILE`, `IOS_WATCH_WIDGETS_PROVISION_PROFILE`),
  cinq bundles tamponnés, plateforme watchOS installée si absente ;
  `scripts/sync-ios-version.mjs` couvre les trois nouveaux plists.
  Depuis le 2026-10-08, ces profils ne sont plus des secrets obligatoires :
  `scripts/ios-provision.mjs` (logique pure et testée dans
  `scripts/ios-signing.mjs`, `src/test/ios-signing.test.mjs`) enregistre les
  bundle ids, active HealthKit et fait ou refait chaque profil App Store par
  l'API ; un bundle sans profil est retiré de l'archive. Les widgets ne sont
  plus dans l'App Group (`Widgets.entitlements` supprimé).

## La conversation vocale (2026-10-08, ADR-0093)

Lot P7 de la parité (ADR-0078), desktop et téléphones : parler à l'assistant
et l'entendre répondre, mains libres.

- **La boucle en Rust** (`src-tauri/src/voice/`) : détecteur d'énergie local
  (`vad.rs`), découpe en phrases du flux de la réponse (`sentences.rs`),
  machine d'états pure (`machine.rs`, `engine.rs`), une session par thread
  qui possède micro et haut-parleur (`session.rs`, `io.rs`). Transcription
  par le rail de la dictée (`/v1/dictate`), voix par `/audio/speech` (proxy
  média, donc mode protégé et heures calmes compris), une phrase rendue
  d'avance, pas plus.
- **Le tour est celui du shell** : la webview l'envoie par le `send` du
  composer (desktop : `submitHermesSession` ; téléphone : `send` de
  `AgentScreen`) et renvoie la réponse au fil du flux
  (`src/lib/voice/voice-controller.ts`, `reply-snapshot.ts`).
- **Écho** : Voice-Processing I/O sur iOS et macOS (`io_apple.rs`, session
  `.voiceChat` sur iOS ; `coreaudio-rs` est désormais une dépendance macOS
  aussi, déjà tirée par cpal), préréglage `VoiceCommunication` d'Oboe sur
  Android (`io_android.rs`), seuil d'interruption relevé sur Windows et
  partout où l'unité ne démarre pas (`prefer_echo_cancelling` dans `io.rs`).
- **Caméra / écran** : aperçu caméra dans la webview (téléphones), image
  d'écran par le helper audio système sur Mac (`--screenshot`,
  ScreenCaptureKit), par un `BitBlt` GDI de l'écran principal sur Windows
  (`screen_windows.rs`, fenêtres de l'app exclues par
  `WDA_EXCLUDEFROMCAPTURE` le temps de la copie ; feature
  `Win32_Graphics_Gdi` ajoutée à `windows`).
- **Auto-test réel** (debug) : `SUBROSA_VOICE_SELFTEST=1` ou le test ignoré
  `voice::selftest` fait passer une question parlée (rendue par la vraie
  voix) par détecteur, dictée, chat, découpe et voix, et chronomètre chaque
  étape (`voice/selftest.rs`, commande dans son en-tête).
- **Mode protégé** : « Voix » coupée appliquée en Rust
  (`protected_mode::check_voice`).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/components/agent/AgentWorkspace.tsx` | Le bouton micro du composer devient `DesktopComposerVoice` (dictée + conversation vocale) | Réappliquer |
| `src-tauri/native/mac-system-audio-recorder/main.swift` | Mode `--screenshot` (ScreenCaptureKit, sans les fenêtres de l'app) | Réappliquer |
| `src-tauri/build.rs` | Frameworks `ScreenCaptureKit`, `ImageIO`, `UniformTypeIdentifiers` pour ce helper | Réappliquer |
| `src-tauri/Info.plist` | Texte du micro : la conversation vocale | Réappliquer |

### Pièges

- `cpal` n'ouvre que Remote I/O sur iOS et le préréglage `VoiceRecognition`
  sur Android : sans les deux modules natifs, pas d'annulation d'écho.
  Non vérifié sur appareil au moment de l'écriture ; une entrée qui reste
  muette 3 s est rouverte sur les flux simples.
- `useCallback` ne garde la forme compacte de Biome que pour une flèche sans
  paramètre : le tour parlé passe à `send` par une ref (`spokenRef`).

## L'extension de navigateur (2026-10-08, ADR-0100)

- `browser-extension/` : paquet du workspace pnpm sans dépendance (Manifest
  V3, panneau latéral et popup sur une seule page, menu de sélection,
  `_locales` en et fr). `pnpm --filter @subrosa/browser-extension build`
  produit `dist/chrome`, `dist/firefox` et les zips des boutiques. Doc :
  `docs/browser-extension.md`.
- `src-tauri/src/browser_extension/` : enregistrement de l'hôte de messagerie
  native par navigateur (`host_manifest.rs`), le binaire en relais
  (`relay.rs`, détecté dans `main.rs` avant Tauri), socket ou tube nommé
  (`endpoint.rs`), appairage par code (`pairing.rs`), décision pure par trame
  (`session.rs`), écoute et tour agent-lite (`server.rs`). Desktop seulement.
- Réglages › Extension de navigateur : `BrowserExtensionSection.tsx`.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/main.rs` | Le binaire lancé par un navigateur devient le relais et sort avant Tauri | Réappliquer |
| `src-tauri/src/lib.rs` | Module `browser_extension` (desktop), `setup`, cinq commandes dans la liste desktop | Réappliquer |
| `src-tauri/Cargo.toml` | Fonction `io-std` de tokio (desktop) pour le relais | Réappliquer |
| `src/components/settings/AppSettings.tsx`, `src/components/sidebar/Sidebar.tsx` | Onglet « Browser extension » | Réappliquer |

### Pièges

- L'id Chromium d'une installation décompressée vient de la `key` du
  manifeste ; un test vérifie qu'il est celui de `CHROMIUM_EXTENSION_IDS`.
  La clé privée n'est pas gardée : elle ne sert à rien pour une installation
  décompressée, et les boutiques attribuent leur propre id, à ajouter à la
  liste avant la sortie de l'app qui doit l'accepter.
- Un build debug et un build release enregistrent le même nom d'hôte ; le
  dernier lancé gagne (la release réécrit ses manifestes au démarrage).
- macOS limite le chemin d'un socket à 104 octets : le fichier s'appelle
  `bx.sock`, et un chemin trop long désactive l'extension plutôt que de
  tronquer.

## Santé et finances (2026-10-08, ADR-0099)

- `src-tauri/src/health/` : mesures choisies, lecture seule (`native.rs` :
  HealthKit par `native/health-kit/HealthBridge.m` compilé dans `build.rs`,
  Health Connect par `HealthConnect.kt`), un résumé par mesure et par jour
  (`health_days`, migration 068), choix de l'appareil dans `health_metrics`,
  résumé pur (`summary.rs`) et outil `health_summary` (`tool.rs`).
- `src-tauri/src/finance/` : relevés CSV (`csv.rs`, préréglages par en-têtes),
  OFX/QFX (`ofx.rs`), camt.053 (`camt.rs`), table `transactions` et règles
  (`store.rs`, `rules.rs`, migration 069), suggestions du modèle confirmées
  (`suggest.rs`), synthèses pures (`summary.rs`), outils `spending_summary` et
  `transactions_search` (`tool.rs`), pont manuel vers le moteur de budget
  (`bridge.rs`). Jeux d'essai réalistes dans `finance/fixtures/`.
- `src-tauri/src/personal_data.rs` : les trois outils pour agent-lite
  (`agent_lite/extensions.rs`) et la dernière route du proxy local pour le MCP
  de contexte du desktop (`hermes/june_context_mcp.py`).
- Synchronisation : `health_days`, `transactions`, `finance_rules` dans
  `account/sync_tables.rs`, filtrés par `stays_local` ; `enqueue_existing`
  envoie l'existant quand la personne active la synchronisation.
- Front : `src/lib/health.ts`, `src/lib/finance.ts`,
  `src/components/personal-data/` (vues partagées, feuille d'import avec
  correspondance des colonnes), entrées du menu latéral desktop
  (`PersonalDataNav.tsx`) et Réglages du téléphone (`PersonalDataScreen.tsx`).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/hermes_bridge.rs` | La route `_` du proxy délègue à `personal_data::proxy_route` (qui répond 404 au reste) | Réappliquer |
| `src-tauri/src/hermes/june_context_mcp.py` | Trois outils santé et finances, annoncés avec les coordonnées du proxy | Réappliquer |
| `src-tauri/src/lib.rs` | Modules `finance`, `health`, `personal_data` ; 21 commandes dans les deux listes | Réappliquer |
| `src-tauri/build.rs`, `src-tauri/Cargo.toml` | HealthKit lié et compilé pour iOS ; `regex` et `encoding_rs` (déjà dans le lockfile) | Réappliquer |
| `src/app/App.tsx`, `src/components/sidebar/Sidebar.tsx`, `src/app/tab-meta.tsx` | Vues Santé et Finances | Réappliquer |

### Pièges

- `Steps` et `Period` existent déjà dans les catalogues au sens « étapes » et
  « époque » : les libellés de santé disent `Step count`, `{count} steps walked`
  et `Time range`.
- L'entitlement HealthKit casse l'export si le profil ne le porte pas : la
  lane iOS le retire alors (avertissement) au lieu d'échouer.
- La bibliothèque Health Connect exige minSdk 26 : le module du plugin passe
  de 24 à 26 (l'app est à 29).

## Publier : pages, sites, profils, catalogue d'assistants (2026-10-08, ADR-0097)

Commit `95064c54`. `src-tauri/src/account/publications.rs` : une publication
est du texte clair que le service rend sur une origine à lui.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | 13 commandes `account::publications::*` (pages, sites, profil public, assistants, catalogue) dans les deux listes | Réappliquer |
| `src/app/App.tsx` | `AssistantImportHost` et destination `assistantImport` | Réappliquer |

## Les espaces : projets partagés et discussions de groupe (2026-10-08, ADR-0098)

Commit `09c45b63` (P9-WP23). `src-tauri/src/account/spaces/` (chiffré de bout
en bout, la clé change avec les membres ; protocole dans
`docs/security/spaces-protocol.md`).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | 24 commandes `account::spaces::commands::spaces_*` dans les deux listes | Réappliquer |
| `src-tauri/Cargo.toml` | `x25519-dalek`, `ed25519-dalek` (déjà dans le lockfile) ; `hpke` en dev-dependency | Réappliquer |
| `src-tauri/src/db/migrations.rs` | `071_spaces.sql` | Réappliquer |
| `src/components/folders/ProjectSettingsDialog.tsx` | `ShareProjectButton` | Réappliquer ; chemin aussi créé par upstream (`6dfca0b0`) : add/add |

## Le client web (2026-10-08, ADR-0101, ADR-0104)

Commits `8c5e83b6` (WP19), `1cd5582f` (WP20a) et `45453cab` (WP20b). Le client
web vit dans `website/` (`/app`) et partage `packages/chat-core/` ; il fait
tourner agent-lite à partir des mots de Rust (exports de test
`agent_lite/web_client_export.rs`, `agent_lite/web_features/`).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `package.json` | Dépendance `@subrosa/chat-core: workspace:*` | Réappliquer |
| `pnpm-workspace.yaml` | Paquet `packages/chat-core` | Réappliquer ; chemin aussi créé par upstream (`3dac8359`) : add/add |
| `biome.json` | `packages/chat-core/src/**` inclus | Réappliquer |
| `THIRD_PARTY_NOTICES.md` | PDF.js (Apache-2.0), chargé par le client web pour un PDF joint | Obligatoire |
| `src-tauri/src/connectors/oauth.rs`, `connectors/triggers.rs` | `PENDING_TTL_SECS`, `MAX_SEEN`, `MAX_FIRES_PER_CHECK` passent en `pub(crate)` pour les tests du web | Réappliquer ; add/add (voir Connecteurs) |
| `src-tauri/src/agent_lite/mod.rs` (fork, fichier chaud) | `mod web_client_export` et `mod web_features` (tests), `search_references_definition` partagé | Réappliquer |

## Le relais des connecteurs par une app ouverte (2026-10-08, ADR-0107)

Commit `d794c5d0`. `src-tauri/src/connectors/relay.rs` : un connecteur qu'un
onglet ne peut pas joindre devient une course confiée à une app ouverte ;
agenda dans le brief web, adhésion à un espace depuis l'onglet.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | `connector_relay_settings`, `connector_relay_set_enabled` dans les deux listes | Réappliquer |
| `src-tauri/src/db/migrations.rs` | `074_connector_relays.sql` | Réappliquer |
| `src-tauri/src/connectors/mod.rs` | `pub mod relay` | Réappliquer ; add/add (voir Connecteurs) |

## Une suppression plus récente l'emporte, les changements arrivent par attente (2026-10-11, ADR-0108 et 0109)

Rapporté : la synchro « met du temps » et « des éléments effacés sur l'un ne
s'effacent pas bien ». Deux ADR, une PR, un harnais deux appareils.

- **Suppressions** (`account/sync.rs`, ADR-0108) : `synchronize` **reçoit
  avant d'envoyer** (`pull` puis `push`) ; chaque révision reçue passe par
  `admit` sous un `SAVEPOINT` (une révision illisible, `sync_format_invalid`,
  est parquée en voie `inbox` d'`account_sync_issues` et la page continue ;
  sans le savepoint, `applying=1` pouvait survivre à l'échec et faire taire
  tous les triggers) ; une tombale non scellée **absorbe** la révision vivante
  qui arrive ; au scellement (`seal`) une tombale nomme toutes les sœurs
  connues dans `resolved_revisions` ; côté receveur `deletion_applies`
  remplace `deletion_is_clean` (tête absente, ou tombale = tête, ou parent =
  tête, ou tête acquittée, ou tête < révision UUIDv7, et enfants propres) ;
  `apply_deletion` purge les lignes d'outbox parquées de l'objet et marque
  appliquées les lignes d'inbox de ses enfants ; `settle_clean_deletions`
  réévalue chaque carte de suppression et pose la tête sur la tombale.
  `recently_deleted`/`restore_deleted` lisent le journal local (horodatage
  = UUIDv7 de la tombale, 30 jours, notes et souvenirs) ; la restauration est
  un enfant vivant de la tombale, donc appliquée partout. `mirror_history`
  (`conversations.rs`) refuse de recréer une tâche dont la tête est une
  tombale ; `delete_locally("agent_tasks")` met la session Hermes dans
  `account_sync_removed_files` (voie `hermes-session`) ; la ligne reste
  jusqu'à ce que le webview l'ait vidée par les commandes partagées
  `account_hermes_sessions_removed` / `account_hermes_session_forgotten`
  (hook `useHermesSessionsRemovedElsewhere`, monté par
  `useDesktopChatArchive`, qui supprime la session dans le runtime puis
  rejoue `AGENT_DELETE_SESSION_EVENT`), un événement vers un webview pas
  encore monté étant perdu.
- **Vitesse** (ADR-0109) : `push` envoie par lots de 50 lignes / 4 Mio
  (`next_outbox_batch`, `seal`, `post_batch`), repli ligne par ligne sur un
  lot refusé (`sync_parent_unknown`, re-scellé par `retry_issues`) ;
  `http_client::account()` est le client partagé (connexion gardée ;
  `tests/egress.rs` interdit un client ailleurs) ; `account::setup` lance un
  **pilote** (`WAKE: Notify`, `poke()`), un **tick** de 2 s qui ne lit que
  SQLite (`sync::has_local_work`, `files::has_work`, pose `LOCAL_WORK` lu
  par `background::has_pending_work`) et un **veilleur** qui tient
  `GET /api/v1/sync/wait?after=` (404 → sondage 5 s ; repli 5→60 s remis à
  zéro quand `lifecycle_epoch` change) ; `background::sweep` synchronise en
  premier ; `pull` demande `limit=500` et `heads=1` quand `cursor == 0` et
  l'inbox est vide ; `files::step` boucle sur un budget de 12 s avec deux
  morceaux en vol, audio le plus récent d'abord, et un 429 réessayé une
  fois. `run` a 45 s (`PASS_DEADLINE`) et attend le verrou 10 s au lieu de
  se taire.
- **Serveur** (`subrosa-cloud`) : route `GET /api/v1/sync/wait` (sémaphore
  `WAIT_SLOTS` propre, `Notify` par compte sur `Service`, recontrôle 5 s),
  paramètre `heads=1` de `GET /api/v1/sync` (têtes + parents directs des
  têtes multiples et des tombales). Rétro-compatible ; aucune migration.
- **Statut et panneau** : migration 076 (`last_received_at`) ;
  `account_status` expose `outbox_count`, `inbox_pending`, `inbox_parked`,
  `files_pending_bytes`, `recently_deleted_count`, `last_received_at` ;
  l'événement `subrosa://sync-updated` porte `{applied, pushed, preserved,
  parked, kinds}` ou `{error}` et n'est émis que si quelque chose a bougé ;
  commandes partagées `account_recently_deleted`, `account_restore_deleted`.
- **Preuve** : `sync_devices_tests.rs` (un faux service de journal en mémoire
  derrière un socket, mêmes règles que `persistence::append/changes`, et deux
  bibliothèques sur un compte : 17 scénarios). Le faux service vit dans le
  fichier de tests parce que `tests/egress.rs` ne reconnaît les modules de
  test que par leur nom (`*_tests.rs`).
- **Revue (10 constats corrigés avant fusion)** : réessai 429 sans corps,
  ligne refusée en 400 qui bloquait la file (`sync_request_refused`), tick
  actif synchro désactivée (`has_local_work` lit `enabled`, `hold_off` après
  un passage impossible), révision vivante appliquée par-dessus une ligne
  parquée (`pending_any` pour le vivant, `pending_unparked` pour les
  tombales), `replay_pending` qui n'avançait plus après 200 lignes en attente
  (pagination par `sequence`), suppression croisée avec un envoi raté (tête
  locale tombale = réglé), `heads=1` décidé une fois par réception, voie
  fichiers à un sens par itération avec 30 s de marge, cartes résolues après
  le scellement seulement, session Hermes drainée par commande.
- **À re-merger** : tout ce qui précède est fork-side ; aucun fichier
  upstream touché hormis `background.rs` (ordre du balayage) et
  `http_client.rs` (client partagé).

## Le compte tient dans son quota (2026-10-12, ADR-0110)

Rapporté : plus rien ne se synchronise entre les appareils d'un compte. Mesuré :
quota de 5 Gio plein à 62 octets près depuis le 6 octobre, 413 toutes les
5 s, fichiers à 99,5 % (audio WAV 48 kHz, enveloppe base64 +33 %, orphelins
jamais rendus).

- **Service** (`subrosa-cloud`, migration 0014) : réserve du journal
  (`journal_reserve_bytes`, 413 `storage_files_full` pour les fichiers),
  `DELETE /api/v1/blobs/{id}` (409 si partagé, id en attente du drain non
  réinscriptible), `GET /api/v1/blobs` (page ou noms, âge, partage),
  `storage` facultatif dans `/me`, `X-Subrosa-Version` noté sur l'appareil
  (`devices.app_version`). Rétro-compatible.
- **Client** : `account/storage.rs` (retenues, porte de version, ensemble des
  morceaux cités, libérations planifiées depuis les tombales du journal et par
  balayage, drain vérifié), `account/compaction.rs` (copie compacte, verrou par
  ids v5, réparation des manifestes), `crypto::seal_binary/open_chunk`,
  `audio::decode::decode_to_compact_wav` (16 kHz sans gain), migration 077,
  commandes partagées `account_storage_status` / `account_storage_set_sending`
  (les deux listes), carte `AccountStorageCard.tsx`, client web
  (`website/src/client/gallery.ts::openChunk`).
- **Fichiers upstream modifiés** : aucun hors du périmètre compte du fork
  (`audio/decode.rs` gagne une variante sans gain ; `http_client.rs` un en-tête
  par défaut pour le client du compte).
- **Preuve** : 4 tests d'intégration serveur (Postgres réel), 7 scénarios deux
  appareils dans `sync_devices_tests.rs` (faux service étendu : quota,
  blobs, `/me`, `/devices`), tests unitaires crypto/porte/versions, test web
  des deux enveloppes.
- **Pièges** : `account_file_manifests.artifact_id` est unique (la copie
  remplace la forme d'origine : suppression puis insertion, et l'application
  distante remplace par `artifact_id`) ; une liste d'appareils vide ne doit pas
  ouvrir la porte ; `compaction::step` vérifie la porte lui-même.

## L'audio part après la transcription (2026-10-13, ADR-0112)

Demande : « puisque les audio sont retranscrits dans les notes, pourquoi les
conserver ? » Choix : 7 jours après la transcription, partout, existants compris.

- `account_preferences` (migration 078, table synchronisée, kind `settings`,
  id fixe `recording_retention::PREFERENCES_ID`) porte `audio_retention_days`.
- `src-tauri/src/recording_retention.rs` : `purge`/`purge_in` (la purge de
  Réglages › Stockage, qui retire aussi la copie du compte via
  `account::forget_recording`), `tick` horaire (pilote de synchro + sweep),
  commandes partagées `recordings_retention` / `set_recordings_retention`
  (les deux listes) ; `diagnostics::purge_transcribed_recordings` y délègue.
- Exclusions `a.purged_at IS NULL` dans la voie d'envoi et la compaction.
- Réglages › Stockage : le bouton manuel devient « Supprimer les
  enregistrements automatiquement », avec confirmation quand des
  enregistrements partent tout de suite.
- Preuve : scénario deux appareils dans `sync_storage_tests.rs` (vérifié par
  mutation), tests de l'écran.

## Ce qu'une note enregistre : micro, ordinateur, ou les deux (2026-10-14, ADR-0113)

Demandé : « pour les notes, enregistrer le micro ou le son de l'ordinateur
(Zoom, Teams) ». Conception notée dans
`docs/plan-sources-enregistrement-2026-10-14.md` (6/10 puis 10/10).

- **Trois modes nommés par la situation** : « Micro et ordinateur » (appel),
  « Micro seul » (réunion en personne), « Ordinateur seul » (`SystemOnly`,
  webinaire ou vidéo : le micro n'est jamais ouvert). `capture.rs` porte une
  voie micro optionnelle (`MicrophoneLane`) ; la ligne de session décrit la
  voie principale (`RecordingSourceMode::primary_source`).
- **Le choix est mémorisé** (`os-june:recording-source-mode`,
  `src/lib/recording-source-mode.ts`, hook `src/app/useRecordingSources.ts`).
  Défaut : « Micro et ordinateur ». La disponibilité ne réécrit jamais le
  choix : chaque démarrage le résout (`resolveRecordingStart`). Repli visible
  vers le micro seul, jamais vers le micro en « Ordinateur seul ». Une réunion
  détectée (HUD macOS) démarre toujours en « Micro et ordinateur ».
- **Windows** : WASAPI loopback dans le processus (`audio/system_windows.rs`),
  rembourrage au temps mural (`audio/system_timeline.rs`, testé partout),
  derrière la façade `audio/system.rs` partagée avec le helper macOS.
  `diagnostics::capabilities` passe `system_audio` à vrai sur Windows.
- **Silence** : avertissement `system_audio_silent` pendant la prise si
  l'ordinateur n'a jamais été entendu en 20 s (le dock le traduit et permet
  de le fermer) ; une prise « Ordinateur seul » muette échoue avant toute
  transcription payante (`domain/silent_sources.rs`).
- **Relance** : `retry_processing` relit le mode stocké (`retry_source_mode`)
  au lieu de forcer `MicrophonePlusSystem` et d'envoyer une voie ordinateur
  seule au chemin micro.
- **Interface** : `SourceModeChoice.tsx` (panneau d'enregistrement et
  Réglages › Audio), deux pastilles de voie dans `RecorderBar`, point
  d'avertissement sur `GlobalRecorderPill`, libellé « Ordinateur » au lieu de
  « Système » dans la transcription.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/audio/capture.rs` | Voie micro optionnelle (`MicrophoneLane`), statut par voie, avertissement ordinateur muet | Réappliquer |
| `src-tauri/src/audio/system_macos.rs` | `status()` rend `SystemLaneStatus`; non compilé sur Windows | Réappliquer |
| `src-tauri/src/audio/mod.rs` | `readiness`, `system`, `system_timeline`, `system_windows` | Réappliquer |
| `src-tauri/src/commands.rs` | Disponibilité déplacée dans `audio/readiness.rs`, source principale à la fin, routage de la relance | Réappliquer |
| `src-tauri/src/domain/processing.rs` | Partition des voies muettes déplacée dans `silent_sources.rs`, échec avant transcription | Réappliquer |
| `src-tauri/src/domain/types.rs` | `SystemOnly`, `includes_microphone/system`, `primary_source` | Réappliquer |
| `src-tauri/src/diagnostics.rs` | `system_audio: true` sur Windows | Réappliquer |
| `src-tauri/src/voice/mod.rs` | `pub(crate) mod resample` | Réappliquer |
| `src/app/App.tsx` | État des sources dans `useRecordingSources`, démarrage résolu, réunion détectée forcée | Réappliquer |
| `src/components/note-editor/NoteEditor.tsx`, `NoteFailureBanner.tsx` | Choix à trois, notice de repli, avertissements traduits, « Ordinateur » | Réappliquer |
| `src/components/settings/AppSettings.tsx`, `AppSettingsTabs.tsx` | Ligne « Ce que les notes enregistrent » | Réappliquer |
| `src/components/recorder/RecorderBar.tsx`, `GlobalRecorderPill.tsx` | Pastilles de voie, libellés traduits, point d'avertissement | Réappliquer |
| `src/lib/source-readiness.ts`, `recording-status.ts`, `tauri.ts` | `systemOnly`, `checkSoundOutput`, statut de départ par voie | Réappliquer |

### Pièges

- **Le micro ne doit jamais s'ouvrir en « Ordinateur seul »** : ni repli, ni
  ouverture « pour rien ». C'est la seule promesse de ce mode.
- **Le défaut a changé** : FR-002 de la spec 002 est remplacé (addendum).
- **À valider sur machine réelle** : rien du loopback Windows ne se teste en
  CI (seul `cargo check` y tourne). Silences longs, changement de sortie
  (haut-parleurs vers casque USB ou Bluetooth), sorties 44,1/96 kHz et 5.1,
  veille. Sur macOS : pas d'indicateur micro orange en « Ordinateur seul ».
- **Contrôle local sous Linux** : le crate ne compile pas sans `keyring` pour
  Linux ; pour vérifier dans un bac à sable, ajouter temporairement la
  dépendance (ne pas la committer). `cargo check --target
  x86_64-pc-windows-gnu` (mingw-w64) vérifie le code Windows.

## Les posters de la galerie téléphone (2026-10-17)

Après une grande synchronisation, ouvrir la galerie de l'iPhone gelait la page :
chaque vignette de photo près de l'écran décodait l'image entière dans le webview
(les posters ne voyagent pas, les fichiers oui), des dizaines à la fois sur le
fil unique de la page, parfois jusqu'à ce que WebKit abandonne pour mémoire.
Le pire était aggravé par l'inventaire de sync, qui reparcourait toute la
galerie à chaque passe en ouvrant une transaction par fichier déjà connu.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/carpe_diem/posters.rs` (nouveau) | Poster d'une image fait en natif (décodage, vignette 512 px, JPEG aplati sur blanc via `hermes_image_fit::flatten_onto_white`), sur un thread bloquant, **une image à la fois** (`Semaphore::const_new(1)`), mesures portées aux mesures de l'objet (`posterVersion`, `width`, `height`). Commande partagée `carpe_diem_media_make_poster` (**les deux** listes `generate_handler!`). Le nom passe par `media_protocol::file_name_of` : rien hors de la galerie, images seules. | Réappliquer tel quel (fork-side) |
| `src-tauri/src/account/files.rs` | À l'atterrissage d'une image synchronisée, poster fait tout de suite (détaché, best-effort : une suspension qui le perd est rattrapée à la demande par la vignette qui n'en trouve pas) | Réappliquer |
| `src-tauri/src/account/studio.rs` | L'inventaire lit les ids connus (manifests + uploads) en une requête `UNION` et saute les fichiers connus sans transaction par fichier | Réappliquer |
| `src-tauri/src/hermes_image_fit.rs` | `flatten_onto_white` devient `pub(crate)` | Réappliquer |
| `src-tauri/src/studio_project.rs` | `merge_measures` devient `pub(crate)` | Réappliquer |
| `src/lib/artifact-media.ts` | `artifactThumbnail` demande le chemin natif d'abord pour une image ; le repli canvas passe par la même file un-à-la-fois que les clips | Réappliquer |

### Pièges

- **Ne jamais persister un chemin absolu** : le conteneur de données change
  d'emplacement à chaque réinstallation (voir AGENTS.md) ; `listArtifacts`
  redérive les chemins du listing disque.
- Les clips gardent leur chemin webview (pas de décodeur vidéo livré),
  sérialisés comme avant.
- La base locale reste en `journal_mode=delete` : une longue transaction de
  sync peut encore faire attendre les lectures des écrans. Le passage à WAL
  touche le MCP Python (lecture seule) et les sauvegardes ; à part.
- À valider sur un vrai iPhone : synchroniser quelques centaines d'images
  depuis le bureau, puis ouvrir la galerie.

## Le HUD des agents sous Windows, et déplaçable (2026-10-21)

Signalé sur Windows : le HUD des sessions (« 1 running ») portait une barre de
menu repliée « Sub Rosa File Edit View Window Help », un cadre à la couleur
d'accentuation autour de la pastille, un libellé tronqué (« 1 runni… »), et il
restait collé dans son coin. Quatre causes, aucune propre à une session :

- **Menu** : sous Windows et Linux, `app.set_menu` pose le menu de l'app sur
  *chaque* fenêtre, overlays compris (Tauri 2). `setup_app_menu` le retire de
  toutes les fenêtres sauf `main` ; les HUD de dictée et de réunion et la barre
  de chat en profitent aussi.
- **Ombre** : sur une fenêtre sans décoration, `set_shadow(true)` ajoute sous
  Windows 11 un cadre DWM de 1 px (couleur d'accentuation au focus) et des
  coins de 8 px autour d'une pastille de 16 px. L'ombre native reste sur macOS
  ; ailleurs la surface porte un filet intérieur (`data-native-shadow`). Même
  correction pour le HUD de réunion (le cadre entourait toute sa fenêtre
  carrée de 76 px, gouttières comprises, d'où le même filet sur la pastille)
  et pour la barre de chat (qui a déjà sa bordure CSS). Le HUD de dictée
  coupait déjà l'ombre au démarrage.
- **Langue** : tout le texte du HUD passait à côté de `t()` (« 1 running »
  dans une app en français) : `agent-hud.ts` est du TS pur, que le garde
  `i18n-guard` (TSX seulement) ne lit pas. Il passe par `t()`, le balisage
  anglais de `agent-hud.html` est réécrit au chargement, et un changement de
  langue fait dans la fenêtre principale arrive par l'événement `storage`
  (la fenêtre du HUD ne se recharge jamais).
- **Largeur** : la surface repliée était en `fit-content`, plafonnée par la
  fenêtre qu'on dimensionne justement à partir de cette mesure : un libellé
  plus long que le précédent (« Done » puis « 1 running ») restait tronqué.
  Elle est en `max-content` (bug présent aussi sur macOS).
- **Déplacement** : le geste du HUD de réunion (au-delà de 4 px une pression
  devient un glisser natif, sinon c'est un clic). La pastille bascule donc au
  relâchement, plus à l'appui. `agent_hud_start_drag` / `agent_hud_end_drag`
  marquent la fenêtre « déplacée » ; la mise en page suivante lit sa vraie
  position et retient son coin haut-droit (l'ancre), puis la replie dans la
  zone de travail de l'écran le plus proche. Pas d'écoute des `Moved` : ils ne
  distinguent pas un glisser des redimensionnements du HUD, que macOS signale
  aussi comme des déplacements, en retard. Position gardée pour la session
  seulement, comme les deux autres HUD.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | `remove_menu` des fenêtres autres que `main` hors macOS ; deux commandes `agent_hud::` (liste desktop seule) | Réappliquer |
| `src-tauri/src/agent_hud.rs` | `AgentHudPlacement` (ancre + marque), commandes de glisser, placement ancré et replié, pas d'ombre native sous Windows | Réappliquer |
| `src/agent-hud.ts` | Geste glisser/clic, bascule au relâchement, focus pendant une pression ignoré, `data-native-shadow` | Réappliquer |
| `src/styles/agent-hud.css` | `width: max-content`, filet sans ombre native | Réappliquer |
| `src/lib/tauri.ts` | `agentHudStartDrag`, `agentHudEndDrag` | Réappliquer |
| `src-tauri/src/meeting_hud.rs`, `src-tauri/src/chat_bar/mod.rs` | `set_shadow(!cfg!(target_os = "windows"))` | Réappliquer |
| `src/meeting-hud.ts`, `src/styles/meeting-hud.css` | `data-native-shadow`, filet sans ombre native | Réappliquer |
| `src/locales/*.json` | Les 11 phrases du HUD, dans les cinq langues | `pnpm i18n:extract` |

### Pièges

- **À valider sur machine réelle**, Windows surtout : le glisser natif, la
  détection de fin (premier `pointermove` sans bouton), et l'absence de cadre.
- `tauri.conf.json` garde `"shadow": true` pour ces fenêtres : c'est l'appel
  au démarrage qui décide, par plateforme. Ne pas remettre `set_shadow(true)`
  sans condition à la fusion.
- Reste ouvert : sous Windows le HUD de réunion contre-tourne ses barres quand
  on le gare sur un côté (`meeting-hud-zone`), alors que la rotation native qui
  devait les accompagner n'existe que sur macOS. Ses libellés d'accessibilité
  sont aussi hors de `t()`.

## Le contrat des événements de code et le CLI sans interface (2026-10-23, ADR-0123)

Lots C0.3 (moitié contrat) et C0.2 du plan Code. Un run de code se raconte en
`CodeEvent` quel que soit le moteur : `src-tauri/src/code/event.rs` (la
référence, qui écrit `src/lib/code/fixtures/code-events.v1.json`),
`src/lib/code/events.ts` (types et validateur, `src/test/code-events.test.ts`
relit la fixture), l'adaptateur pur de la passerelle Hermes
`src-tauri/src/code/hermes_adapter.rs` (épinglé par un vrai run enregistré,
`hermes-v0.19-run.frames.json` → `.events.json`). Premier hôte :
`subrosa-code run` (`src-tauri/src/code/cli/`, binaire `src/bin/subrosa-code.rs`
derrière la feature `code-cli`), documenté dans `docs/code-cli.md`.

Ce qui demandait un `AppHandle` prend maintenant des chemins, sans rien
recopier : le cœur du sidecar, du rendu de config, du garde, du profil
Seatbelt et du transfert des complétions est partagé entre l'app et le CLI.
`hermes_bridge/headless.rs` est un sous-module du pont, il lit ses fonctions
privées ; l'app appelle désormais `headless::runtime_current` et
`headless::write_sandbox_profile`.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | `pub mod code;` | Réappliquer |
| `src-tauri/Cargo.toml` | `default-run = "os-june"`, `[[bin]] subrosa-code` avec `required-features = ["code-cli"]`, `[features] code-cli`, `signal` pour tokio (desktop) | Réappliquer |
| `src-tauri/src/hermes_bridge.rs` | La branche `/v1/chat/completions` du proxy appelle `provider_proxy::forward_chat_completions` ; `managed_hermes_runtime_current` et le corps de `prepare_sandbox` délèguent à `headless` ; `pub(crate) mod headless;` (le fichier perd des lignes) | Réappliquer |
| `src-tauri/src/hermes_bridge/provider_proxy.rs` | `forward_chat_completions` (déplacé de `hermes_bridge.rs`, mémoire de projet seulement avec un `AppHandle`) | Réappliquer |
| `src-tauri/src/hermes_bridge/guard.rs` | `install_headless` (plugin et registre vide) | Réappliquer |
| `src-tauri/src/carpe_diem/sidecar.rs` | `backend_program`, `configure_backend`, `spawn_with_secrets` extraits de `build_command`/`apply_june_api_env`/`start_backend` ; `probe`, `free_port`, `HEALTH_TIMEOUT`, `LOCAL_USER_ID` en `pub(crate)` ; `probe` compilé aussi sur desktop | Réappliquer |
| `src-tauri/src/carpe_diem/settings.rs` | `load_from_config_dir`, `file_base_url` | Réappliquer |
| `src-tauri/src/hermes_working_dir.rs` | `validate_working_dir_at` (le dossier de données passé par l'appelant) | Réappliquer |
| `src-tauri/src/app_paths.rs` | `app_data_dir_for_build` et `use_prod_data_dir` en `pub(crate)` | Réappliquer |
| `docs/hermes-upgrade-checklist.md` | Étape 5 : réenregistrer le run de code à chaque bump | Réappliquer |
| `src-tauri/src/june_api.rs` | `turn_usage_from_headers` remplit `cost_reported` (présence de `x-june-cost-usdc-micro`) | Réappliquer |
| `src-tauri/src/carpe_diem/{cache_stats,stream_usage}.rs` | Compteurs du budget du CLI hors webview (`#[serde(skip)]`) : `priced_turns`, `unmetered_streams`, `open_streams` ; un `StreamUsageTap` lâché avant sa fin compte comme non mesuré (`Drop`) | Réappliquer |
| `src-tauri/src/carpe_diem/{mod,orphan}.rs` | `orphan` en `pub(crate)`, `reap_group` (le groupe de processus entier) pour les processus du CLI | Réappliquer |
| `src-tauri/src/protected_mode/mod.rs` | `load_from_config_dir` : le CLI charge le mode protégé sans `AppHandle` (sinon `restrictions()` le lit éteint) | Réappliquer |

### Pièges

- **Tauri embarque tout binaire du paquet** dont les features requises sont
  actives (`get_binaries` du CLI Tauri). Sans `required-features`, le CLI
  partirait dans le `.app`, hors des étapes de signature profonde de
  `release.yml`. Ne pas retirer la feature.
- **Le CLI a son propre home Hermes** (`<data>/code-cli/hermes`) et un verrou
  d'un run par dossier de données : l'app réécrit le `config.yaml` de son home
  avec son port de proxy à chaque démarrage.
- **`thinking.delta` n'est pas du raisonnement** en v0.19 : c'est la ligne de
  spinner (« (¬_¬) synthesizing... »). L'adaptateur l'ignore ; le raisonnement
  est `reasoning.delta`.
- **`hermes_bridge.rs` est au plafond de son cliquet** : tout ajout pour le
  mode sans interface va dans `hermes_bridge/headless.rs`.
- **Le mode plan finit sur un `deny` du dossier** dans le profil du CLI
  (`headless::cli_sandbox_profile`) : le profil de base réaccorde les
  dossiers temporaires dans tous les modes, et en SBPL la dernière règle qui
  correspond gagne. Le venv de l'app (`<data>/hermes-runtime`) n'est jamais
  une racine d'écriture du CLI, et `PYTHONDONTWRITEBYTECODE=1` évite les
  `.pyc`. Le profil de l'app n'a pas changé.
- **`unsetenv` ne retire pas une variable de ce que `ps eww` lit** : le bloc
  d'environnement initial reste en mémoire. `take_env_key` écrase les octets
  de la valeur avant de la retirer, avant que le runtime async démarre.
  Seatbelt n'y peut rien : `process-info*` ne couvre pas `KERN_PROCARGS2`
  (mesuré sur macOS 26), donc aucune règle de ce genre n'a été ajoutée.
- Le CLI désactive le toolset `delegation` (limite temporaire de P0,
  ADR-0123) ; l'app le garde.
- Les fixtures `src/lib/code/fixtures/*.json` sont écrites par les tests Rust
  (`UPDATE_CODE_EVENT_FIXTURES=1 cargo test --lib code::`, puis
  `pnpm biome format --write src/lib/code/fixtures` : la comparaison porte sur
  le JSON, pas le texte), jamais à la main.

## La timeline des étapes de code (2026-10-24, ADR-0124)

Lots C1.1 et C1.2 du plan Code. Chaque appel d'outil qui peut modifier le
dossier d'un run est une étape : le plugin `subrosa_code`
(`src-tauri/src/hermes/subrosa_code.py`, installé et activé comme
`subrosa_guard`) encadre l'exécution dans le middleware `tool_execution` de
Hermes et prévient le **service de code** loopback
(`src-tauri/src/code/service/`, `POST /step/begin` et `/step/end`, jeton dans
l'environnement du runtime) ; l'app prend un `write-tree` dans un dépôt git
fantôme par dossier (`src-tauri/src/code/timeline.rs` et `timeline/`, sous
`<data>/code-timeline/`, alternates vers le dépôt de la personne) et un
watcher `notify` attribue ce qui change entre deux appels (processus de fond
vivant, ou fait à la main). Lignes `code_runs` et `code_run_steps`
(migrations 082 et 083, `src-tauri/src/code/runs.rs`), commandes desktop
`code_timeline_list` et `code_timeline_restore` (`src-tauri/src/code/commands.rs`),
sous-commandes `subrosa-code steps` et `rewind`, événement `step.recorded`
émis par le CLI. Le point de départ de Code mode devient l'étape 0
(`code_review/timeline_review.rs`, addendum d'ADR-0090) ; un `review.json`
version 1 continue sur ses copies.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/hermes_bridge.rs` | `apply_isolated_hermes_env` appelle `crate::code::service::apply_env(cmd, hermes_home)` (le commentaire voisin raccourci d'une ligne : le fichier est au plafond de son cliquet) | Réappliquer |
| `src-tauri/src/hermes_bridge/guard.rs` | `config_block` active aussi `subrosa_code` et écrit `checkpoints.enabled: false` ; `install_plugin` installe le plugin de code | Réappliquer |
| `src-tauri/src/hermes_bridge/headless.rs` | Test du rendu : `subrosa_code` activé, checkpoints éteints | Réappliquer |
| `src-tauri/src/lib.rs` | `code::commands::code_timeline_list`, `code_timeline_restore`, `code_timeline_store_size` et `code_timeline_turn_ended` dans la liste desktop | Réappliquer |
| `src-tauri/src/db/migrations.rs` | `082_code_runs.sql`, `083_code_run_steps.sql` | Réappliquer |
| `src-tauri/Cargo.toml`, `Cargo.lock` | `notify` 8 (desktop, `macos_fsevent`), CC0-1.0 | Réappliquer |
| `src-tauri/src/egress.rs`, `src-tauri/tests/egress.rs` | Commentaire sur la ligne `127.0.0.1` ; test `the_code_service_listens_on_loopback_only` | Réappliquer |
| `src-tauri/tests/shared_commands.rs` | Préfixe desktop `code::commands::` | Réappliquer |

### Pièges

- **Le middleware `tool_execution` peut envelopper un appel deux fois** (la
  boucle de l'agent, puis `handle_function_call`) : le plugin ne compte que le
  cadre extérieur, par `tool_call_id`.
- **`pre_tool_call` ne borne pas une étape** : un lot parallèle passe tous ses
  hooks avant d'exécuter, un `terminal(background=true)` et un sous-agent
  écrivent après leur appel. D'où le middleware et le watcher.
- **Le dépôt fantôme tourne sans la configuration de la personne**
  (`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`) : pas de hook, pas
  de filtre LFS, pas de fsmonitor. Ne pas retirer ces variables.
- **L'index de départ est une copie de celui du dépôt** quand le dossier en est
  la racine (le cache stat évite de tout rehacher) ; un index que git ne relit
  pas (split, sparse) est jeté.
- **La timeline échoue ouvert** : un service muet laisse passer l'outil et
  le journal de Hermes le dit (« runs untracked »). Ne pas la faire échouer
  fermé.
- **Un fichier non suivi de plus de 10 Mio et les fichiers ignorés sont hors
  de la timeline** : un rewind ne les touche jamais.
- Le service est un par processus (app et CLI) : les lots suivants y ajoutent
  leurs routes, sans en créer un second.

### Après l'audit (addendum d'ADR-0124, même date)

- **Un rewind ne défait que le certain.** Fait à la main, processus de fond
  et fichier « incertain » (non nommé par un `patch`/`write_file`, deviné
  entre appels parallèles, écrit pendant qu'un processus de fond vit) sont
  gardés (`keptByHand`, `keptUncertain`) ; `includeUncertain` /
  `--include-uncertain` seulement après confirmation. Colonne `uncertain` de
  `code_run_steps` dans la 083 (jamais livrée : une base de dev qui aurait
  appliqué l'ancienne 083 doit être recréée).
- **Jamais à travers un lien** : `Store::restore` confine les dossiers du
  chemin (aucun lien) et agit sur l'entrée elle-même. Ne pas revenir à
  `path_confinement::confine_new`, qui canonicalise le dernier composant.
- **Verrou de dossier** (`timeline/lock.rs`, `flock` sur
  `<store>/live.lock`) tenu par tout run suivi, app ou CLI ; rewind, run et
  élagage d'un autre processus refusés. `put_step` refuse un numéro déjà
  pris par une autre étape.
- **Aucun `git -C <dépôt de la personne>` hors de `code::repo_git`** : il
  neutralise fsmonitor, hooks, chaque pilote de filtre, transports. Le test
  `no_program_the_repository_configures_ever_runs` pose un vrai piège.
- **Alternates par variable** (`GIT_ALTERNATE_OBJECT_DIRECTORIES` à chaque
  commande), pas par fichier : `Store::secure` voit ce que le magasin a en
  propre et copie dans un pack `.keep` ce qu'il ne fait qu'emprunter.
- **Le plugin retire `SUBROSA_CODE_URL`/`TOKEN` de `os.environ` au
  chargement** (testé contre `_make_run_env` du runtime épinglé), n'encadre
  que `WRITE_TOOLS`, envoie toujours la fin, et `/turn/end` au
  `post_llm_call`.
- **Maintenance commune** (`timeline/maintain.rs`) au début et à la fin d'un
  run, app et CLI : plafond 2 Gio sur les magasins élaguables seulement,
  jamais un run suivi ni en cours de rewind, arrêt quand plus rien n'est
  élagable.

### Seconde passe (même date)

- **Surcharges git par `GIT_CONFIG_COUNT`/`KEY_n`/`VALUE_n`**, jamais `-c` sur
  un nom venu du dépôt (`-c filter.a=b.clean=` ne neutralisait rien). Le git
  du conseil (`council/evidence.rs`) passe aussi par `code::repo_git`.
- **Jeton dans un fichier par lancement du runtime**
  (`<home>/subrosa-code/coords-<uuid>.json`, 0600), chemin seul dans
  `SUBROSA_CODE_COORDS` ; le plugin le lit et le supprime au chargement. Seul
  un lancement `hermes dashboard` en reçoit un (`service::apply_env`, qui
  prend désormais le home : une ligne changée dans `hermes_bridge.rs`).
- **Le plugin cadre tout sauf `UNFRAMED_TOOLS`** (lecture seule vérifiée dans
  la source épinglée, plus `delegate_task` dont les enfants sont cadrés).
- **Verrou `File::try_lock`** (std 1.89, `#[allow(clippy::incompatible_msrv)]`
  : la rust-version déclarée est 1.80) avec 2 s de tolérance : un enfant en
  cours de spawn garde un instant le descripteur (cause de l'échec
  intermittent du test du verrou dans la suite complète).
- **Rewind refusé** tant qu'un autre run du même dossier a un appel ouvert
  (le refus « processus de fond vivant » de cette passe a été retiré à la
  troisième : les écritures sont confinées par descripteurs).
- **Fin de tour côté app** : `codeTurnEnded` dans
  `src/lib/hermes-control-plane/use-session-stream.ts` (toute trame
  terminale) appelle `code_timeline_turn_ended`.
- **Source Hermes épinglée vendorisée** pour la CI :
  `src-tauri/tests/fixtures/hermes-pinned/` (MIT, commit 3ef6bbd2, sha256 dans
  `MANIFEST.txt`, vérifiés contre le runtime installé). À recopier à chaque
  montée de Hermes (le test `the_vendored_runtime_files_are_the_pinned_ones`
  échoue sinon).

### Troisième passe (même date)

- **Écritures confinées par descripteurs** (`src-tauri/src/code/confined.rs`) :
  rewind, revert v1 et v2, dossier des coordonnées. Plus aucun
  `create_dir_all`/`fs::write`/`rename`/`remove_file` par chemin dans ces flux.
  Le refus « processus de fond vivant » est retiré (le rapport dit
  `backgroundAlive`).
- **Vue git sans pilote** (`repo_git::View`) pour les commandes qui peuvent
  lancer un filtre (revue v1, preuves du conseil) : `info/attributes` est lu
  par git quoi que disent `--attr-source`/`GIT_ATTR_SOURCE` (git 2.50).
- **MSRV 1.95** (`src-tauri/Cargo.toml`, `src-tauri/clippy.toml`) :
  `cargo clippy --fix` a simplifié des `map_or`, `repeat().take()` et
  `% == 0` dans des fichiers hors du code (à réappliquer ou laisser au
  prochain clippy) : `src-tauri/src/account/mod.rs`, `src-tauri/src/account/storage.rs`, `src-tauri/src/account/studio.rs`, `src-tauri/src/account/sync.rs`, `src-tauri/src/account/sync_devices_tests.rs`, `src-tauri/src/agent_lite/mod.rs`, `src-tauri/src/ask/semantic.rs`, `src-tauri/src/assistants/media_settings.rs`, `src-tauri/src/assistants/runtime.rs`, `src-tauri/src/audio/echo.rs`, `src-tauri/src/audio/live_preview.rs`, `src-tauri/src/carpe_diem/orphan.rs`, `src-tauri/src/connectors/agent.rs`, `src-tauri/src/connectors/research.rs`, `src-tauri/src/connectors/triggers.rs`, `src-tauri/src/docx.rs`, `src-tauri/src/errands/mod.rs`, `src-tauri/src/image_refine.rs`, `src-tauri/src/memory/extract.rs`, `src-tauri/tests/turn_detection.rs`.
- **Python 3.12 dans le job `rust`** de `.github/workflows/desktop.yml`
  (`actions/setup-python` épinglé par sha) pour les tests de porte.
- **Outils MCP du fork non cadrés** : `UNFRAMED_MCP` du plugin, tenu par un
  test aux noms déclarés par les scripts (un outil ajouté fait échouer le
  test tant qu'il n'est pas relu).

### Quatrième passe (même date)

- **Sous-modules jamais parcourus** : `diff.ignoreSubmodules=all` dans les
  surcharges de `repo_git` et `--ignore-submodules=all` sur chaque diff/status
  (revue v1, conseil). Le conseil reçoit le dossier de données
  (`evidence::gather(.., data_dir)`).
- **Vue sous `<data>/code-git-views/`** (0700, hors des racines d'écriture du
  jail ; `sandbox_write_roots` passe en `pub(crate)` dans `hermes_bridge.rs`,
  même ligne), index et exclude copiés seulement s'ils sont des fichiers
  réguliers (O_NOFOLLOW|O_NONBLOCK).
- **Modes conservés** (`confined::Mode`) ; nom temporaire tronqué à 255 octets ;
  `backgroundAlive` `null` hors run suivi.

### Cinquième passe (même date)

- **Une seule fabrique git** (`repo_git::bare`/`command`/`isolated`) pour tout
  git lancé hors jail, magasin fantôme compris, et **un délai** sur chaque
  commande (`repo_git::output_within`, groupe de processus tué : 30 s, 10 min
  pour un `gc`).
- **Gitlinks retirés de l'index fantôme** avant et après chaque `add` : un
  dépôt imbriqué est opaque (absent des arbres, jamais restauré dedans,
  `nestedRepositories` dans le rapport).
- **Lectures sans suivre de lien** (`repo_git::read_regular`,
  `confined::Root::read`) : `info/exclude` et index du dépôt, fichiers lus par
  la revue v1 et par les preuves du conseil.
- **CLI** : `--data-dir` refusé sous une racine d'écriture du jail
  (`headless::data_dir_jail_root`) ; profil qui refuse l'écriture de
  `code-timeline/` et `code-git-views/`.

### Sixième passe (2026-10-25)

- **Le dossier de travail git vient du dossier accordé**, jamais de la
  configuration du dépôt : `repo_git::locate` remonte jusqu'au `.git` (dossier
  ou fichier `gitdir:`) sans lire `core.worktree`, et `command`, `isolated`,
  les vues et le magasin fantôme règlent `GIT_DIR`/`GIT_WORK_TREE`
  explicitement. Chaque diff, status ou ls-files du dépôt de la personne
  passe `-- .` depuis le dossier accordé (preuves du conseil, revue v1,
  exclusions du magasin) ; les nouveaux fichiers du conseil viennent de
  `ls-files --others -- .`.
- **`repo_git::bare_in`** : le git du magasin neutralise tout pilote
  `filter.*` que sa configuration (ou la globale) définit.
- **Dépôts imbriqués trouvés par leur entrée `.git`** avant chaque `add`
  (dossier suivi devenu dépôt compris), retirés de l'index et exclus ; liste
  gardée dans `<magasin>/nested.txt`, relue à l'ouverture ; jamais restauré
  sous un dossier qui porte un `.git` au moment du retour arrière.
- **Parcours par descripteurs** (`confined::Root::visit`) pour la revue v1
  sans git et les preuves du conseil sans git.
- **CLI** : `--data-dir` résolu avant usage (ancêtre existant le plus profond
  canonicalisé, échec fermé) et refusé dans le dossier de travail ou égal à
  lui (`headless::checked_data_dir`).

### Septième passe (2026-10-26)

- **Changement de méthode : inventaire** de tout ce que git lit et que l'agent
  peut écrire (tableau dans l'addendum « inventory » d'ADR-0124, un test par
  ligne qui compte).
- **Toute commande sur le dépôt de la personne passe par une vue**
  (`repo_git::View`) : configuration, `HEAD` et index écrits par l'app, index
  reconstruit par `read-tree HEAD` (refuse `..`, absolu, `.git`), objets
  seuls empruntés. `command`, `isolated` et `bare` supprimés ; `bare_in` pour
  le magasin (avec `GIT_ATTR_SOURCE` vide : octets bruts, pas d'`ident`/`eol`).
- **`HEAD` résolu par l'app** (`repo_git::head_of`) : `ref:` vers un nom
  `refs/...` simple, sans suivre de lien, `packed-refs` lu comme texte.
- **`locate` échoue fermé** : lien `.git`, `gitdir:` non UTF-8 ou hors de
  l'arbre (sauf worktree lié ou sous-module qui renvoient vers lui),
  `commondir` autre que celui d'un worktree lié, `objects/info/alternates`.
  `GIT_DIR` toujours posé (sous le périphérique nul par défaut) : git ne
  découvre jamais de dépôt.
- **Magasin fantôme jamais ensemencé** depuis l'index de la personne (première
  étape : 0,79 s au lieu de 0,03 s sur 3 683 fichiers) ; `info/exclude` lu
  dans le `common_dir`.
- Dépendance de dev `sha1_smol` (tests qui forgent un index).

### Huitième passe (2026-10-31)

- **Aucun lien à aucun niveau sous `.git`** : `HEAD`, refs, `packed-refs`,
  `commondir`, `info/exclude`, `info/attributes` lus par descripteurs depuis
  le haut de l'arbre (`confined::Root::folder`). Un lien sous `objects/` ou
  `refs/`, un `alternates` ou un `reftable` refusent le dépôt
  (`repo_git::Refusal`), et la revue comme le conseil le disent en une ligne
  (`code_repository_notice`, `repositoryNoticeText`).
- **La vue a ses propres objets** : liens physiques des objets en vrac et des
  packs (`Root::link_files_into`), rien de `objects/info/`. Sur un autre
  volume (`EXDEV`), emprunt sur place avec vérification juste avant chaque
  commande.
- **Le magasin n'emprunte plus** les objets du dépôt (première étape plus
  lente, mesurée dans l'addendum).
- **Première étape** : limite propre (10 min), message qui dit la vraie
  cause, `index.lock` orphelin du magasin nettoyé, dossiers reconstruits
  exclus même dans un dépôt (sauf suivis). Mesures : 40 000 fichiers 46,2 s,
  100 000 fichiers 65,4 s.
- **Plafond de sortie** de git par usage (`output_capped`, `FileTooLarge`).
- **Filtres (LFS) lus par l'app** (`code::attributes`) : Rétablir refuse un
  fichier filtré, les preuves du conseil le nomment dans `<filtered_files>`
  au lieu de le comparer.

### Neuvième passe (2026-11-01)

- **Attributs lus par git** : `code/attributes.rs` supprimé. `View::filtered`
  appelle `git check-attr --stdin -z filter`, deux fois : une avec
  `--source <commit>`, une sur l'arbre de travail avec `info/attributes`,
  le fichier global et `core.ignorecase` de la plateforme.
- **Ancienne revue** : une vue par listage (`tree::Git::new`, vue en
  cache) ; un fichier filtré est listé `notRevertible: "filtered"` au lieu
  de faire échouer la liste.
- **Conseil** : fichiers filtrés marqués `skip-worktree` dans l'index de la
  vue (pas d'argument par fichier).
- **Première étape amorcée** par un pack des objets du commit
  (`Store::seed_from_head`) : 40 000 fichiers 3,5 s (au lieu de 46,2 s),
  100 000 fichiers 13,7 s (au lieu de 65,4 s). Ligne « Preparing the
  timeline for this folder » dans le compositeur après 3 s.
- **Dossiers reconstruits** : seul le dossier qui contient un fichier suivi
  est suivi (négation ancrée).

### Dixième passe (2026-11-01)

- **« Filtré » = attributs du commit de base seulement**
  (`View::filtered(names, base)` : `check-attr --source <base>` plus le
  fichier global) ; arbre de travail et `info/attributes` jamais lus pour
  décider ; BOM d'un `.gitattributes` du commit normalisé dans un arbre de
  la vue (`attributes_source`).
- **État par contenu** (ancienne revue et conseil) : pointeur LFS (sha256,
  taille), `hash-object --no-filters` en flux pour un fichier trop gros ;
  autre filtre toujours listé. Conseil : `<filtered_files>`,
  `<filtered_changed>`, `<filtered_not_compared>`, `<attributes_warning>`.
- **Avertissements visibles** : `attributesChanged` (revue),
  `code_repository_notice(folder, base)` → `attributes_changed` (verdict).
- **git < 2.40** : liste conservée, raison `git_too_old`.
- **Amorce** limitée au sous-arbre accordé, une échéance, plafond
  `SEED_CEILING`, pack non conservé à vie.
- **« Preparing »** par conversation (`useCodeModePreparing(chatId)`).
- **Tests de `repo_git`** : `test_git()` sans `GIT_*` ni configuration
  globale du développeur, vues `global` sur la configuration de test.
- `tests/egress.rs` : la première ligne d'un pointeur LFS
  (`version https://git-lfs.github.com/spec/v1`) exemptée comme marqueur de
  format (`FORMAT_MARKERS`), pas l'hôte.

### Onzième passe (2026-11-01)

- **Le conseil compare le dossier à la capture de l'app** :
  `evidence::capture` au `council_bind_session` (snapshot du magasin
  fantôme, épinglé `council/<mandat>`, enregistré `snapshot:<tree>` dans la
  colonne `base_commit`), puis `Store::diff_text` entre les deux arbres.
  Plus rien du `.git` de la personne ; sans capture : `uncaptured`.
- **Ancienne revue** : Rétablir n'écrit que des copies de l'app ou des
  octets du commit rehachés objet par objet (`View::verified_entry`,
  `repo_git_verified.rs`), attributs compris ; sinon
  `code_review_unverified`. `sha1_smol` passe en dépendance normale.
- Notice du panneau de verdict et commande `code_repository_notice`
  retirées ; exemption egress réduite à la ligne de pointeur LFS.

### Douzième passe (2026-11-01)

- **Git sous profil Seatbelt** (`repo_git_jail.rs`) : `base()` lance
  `sandbox-exec -p <profil> <git réel>` (binaire trouvé par `git
  --exec-path`) ; lecture du dossier, du magasin ou de la vue seulement,
  écriture du magasin ou de la vue, pas de réseau ni de LaunchServices,
  magasins de secrets refusés. +6,7 ms par commande (4,2 → 10,8 ms).
- **Règles d'exclusion figées** (`shadow_frozen.rs`) : `Store::freeze` au
  début d'un run et au bind du conseil, `snapshot_frozen` ensuite ;
  conseil (`council/capture.rs`) : index propre depuis l'arbre du bind,
  dépôts apparus nommés avec leurs fichiers, manifeste des ignorés,
  fichiers à forme de secret seulement nommés.
- git ≥ 2.42 exigé pour la capture ; `capture_failed` ; captures du
  conseil gardées 14 jours et comptées dans le plafond (`maintain`).
- `Found` (parcours confiné) porte la taille et l'inode.

### Treizième passe (2026-11-01)

- **Gel au fichier** (`shadow_frozen.rs`) : `Frozen { files, whole }` ; un
  dossier entièrement ignoré est déplié fichier par fichier (parcours
  confiné), seuls les dossiers reconstruits et ceux de plus de 100 000
  fichiers restent entiers (nommés dans les preuves).
- **ctime dans le manifeste** (`confined::Found::status_changed`,
  `capture::Stamp::changed`).
- **Config globale lue par l'app, jamais par son git**
  (`repo_git_global.rs`) : `GIT_CONFIG_GLOBAL` = `/dev/null` ou un fichier
  écrit par la vue ; XDG, liens, `[include]` (5 niveaux, dans le home) ;
  problèmes journalisés et dits (`<capture_note>`) ; le profil Seatbelt ne
  lit plus `~/.gitconfig`.
- `without_secrets` apparie chaque section à un chemin par l'en-tête exact
  (échec fermé sinon) ; les preuves échappent noms, stat et patch ; un run
  sans liste figée est refusé (`code_timeline_unfrozen`, 6 langues) ; une
  séance n'est élaguée qu'après sa fin (marqueur `.ended`), ou abandonnée
  depuis 90 jours.

### Quatorzième passe (2026-11-01)

- `add_newly_ignored` échoue fermé : listes de fichiers par `git ls-files
  --others` (NFC), plafond global (100 000) et échéance par instantané,
  dossier au-delà nommé (`LeftOut`, `OverCap`) et étape incertaine ;
  ajout par `update-index --add --remove` (chemin disparu sans effet,
  illisible mis de côté et nommé `NotAdded`) ; gros fichiers ignorés depuis
  nommés (`Large`) ; dossiers gelés entiers nommés (`Whole`) dans la revue
  et le conseil.
- Preuves du conseil : stat, patch et réponse de l'agent dans un bloc à
  jeton aléatoire (`evidence::fenced`), le prompt dit que seul ce marqueur
  ferme le bloc ; noms et attributs toujours échappés.
- `confined::nfc` (macOS) pour le manifeste et les parcours du conseil ;
  `[includeIf]` signalé ; dossier personnel écrit `~` ; revue :
  `leftOut`, `globalConfigUnread` (`CodeReviewPanel.tsx`, 6 langues).
- Coût mesuré : 284 ms contre 155 ms par étape avec un `.cache` ignoré de
  32 000 fichiers.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/Cargo.toml` | `unicode-normalization` 0.1.25 (déjà dans le lockfile) | Réappliquer |

### Quinzième passe (2026-11-01)

- `add -A --ignore-errors` lu (`shadow::add_errors`) : « unable to index
  file » devient `NotAdded`, « does not have a commit checked out » un
  dépôt imbriqué ; toute autre plainte fait échouer l'instantané.
- Rattrapage : `State::missed` / `caught_up` ; l'étape qui enregistre en
  retard est incertaine (jamais « à la main ») ; raisons par étape
  (`RunTimeline::reasons`, `step.recorded.uncertain_because`,
  `code_timeline_list`) ; rewind : `not_seen`.
- Dépôts imbriqués des dossiers ignorés depuis (`ls-files` `dir/`) gardés ;
  revue : `nestedRepositories`, « et N de plus » au-delà de 50.
- Preuves : notes, laissés de côté, secrets, dépôts apparus et ignorés
  modifiés avant le stat et le patch.

### Seizième passe (2026-11-01)

- **Aucun nom tiré du texte d'erreur de git** : `add_errors` supprimé ;
  `Store::after_complaint` (`shadow_checked.rs`) relit `diff-files -z`,
  `ls-files -z --others`, les gitlinks, et vérifie chaque dépôt imbriqué
  sur le disque (`.git` lu par descripteurs).
- Dossier illisible : nommé (`confined::Root::unopenable`), entrées de
  l'index remises depuis l'index d'avant (lien dur `index.before`) ;
  `find_nested` ne prend plus un dossier illisible pour un dépôt ; toute
  sortie stderr d'un add rend l'étape incertaine (`Complained` si rien
  n'est nommable).
- `missed/<run>` dans le magasin, relu par `with_steps` ; verrou d'index
  lu sur le disque ; `not_seen` jamais restauré ; rattrapage sans
  changement expiré ; noms en octets ; `Uncertainty` en camelCase.

### Dix-septième passe (2026-11-01)

- Dossier `0o600` (listable, non traversable) rangé parmi les illisibles
  (`fstatat(".")`), toute plainte des listings = `Complained`, et
  `Complained` ajouté dès que le réajout sur une copie de l'index (tout ce
  qui est nommé exclu) parle encore ; plafond du parcours atteint dit.
- Dossier qui cesse d'être un dépôt imbriqué : rattrapé (`Nested`),
  jamais « à la main ».
- `docs/parity/code.md` : limites de « Undo what the shell wrote » dites ;
  ADR-0124 : ce qui est écrit sous `.git` n'est ni observé ni annulé.

### Dix-huitième passe (2026-11-02)

- `Store::git_folders` : un `.git` (toute casse) qui n'est ni celui de la
  personne ni d'un dépôt imbriqué connu est nommé `InsideGit` (étape,
  revue, conseil, `not_seen` du rewind), jamais lu.
- Dossiers illisibles nommés exclus des listings et du réajout (fichier
  d'exclusion, pathspec, entrées retirées de la copie de l'index) : plus
  de `Complained` permanent ; seule une absence NOUVELLE rend l'étape
  incertaine (`State::fresh`).
- `docs/parity/code.md` : rewind par la CLI aujourd'hui, rail avec C2.3 ;
  valeurs de `why` complètes (`event.rs`, `CodeReviewLeftOut`).

### Revue de sécurité après fusion (2026-11-02)

- Fraîcheur d'un manque par contenu (`Store::miss_print` : stat du chemin
  et des entrées de l'index dessous ; `OverCap`/`Complained` toujours
  frais).
- Recherche des `.git` : budget propre (2 000 000), coupure → `OverCap`
  sur `.`, erreur → `Complained`.
- `exclude_pattern` refuse un nom à caractère de contrôle (`x\n*`) :
  jamais écrit dans un fichier d'ignore ; pathspecs NUL pour les entrées
  suivies, fichiers d'ignore gardés pour le parcours (mesuré : un
  pathspec d'exclusion n'empêche pas l'avertissement de git).

### Vingtième passe (2026-11-02, audit 19)

- Empreinte stable seulement pour un dossier non traversable (son stat) ;
  traversable non listable, fichier, nom non UTF-8, processus
  d'arrière-plan suivi vivant : toujours « neuf ».
- `State::fresh_pending` / `fresh_windows` : toutes les fenêtres ouvertes
  marquées, fraîcheur portée par la prochaine étape, étape sans fichier
  si l'appel n'a changé que du caché.
- `confined::Root::survey` avant l'add (non ouvrables + `.git`, sans
  fstatat quand `readdir` donne le type) ; dossiers exclus de l'add ;
  128 → nouvelle marche et réessai, puis `Complained` sur `.`.
- `large.lst` / `nested.lst` séparés par NUL, contrôles refusés ; la CLI
  émet `left_out` avec chaque étape.

### Vingt et unième passe (2026-11-02)

- `miss_print` supprimé (un lien dur fait avant le chmod contourne toute
  empreinte) : un manque persistant rend chaque étape PARTIELLE
  (`Uncertainty::partial`, fichiers visibles restaurables), un manque
  nouveau rend incertaines les étapes ouvertes, raisons gardées par
  fenêtre (`State::fresh_windows`).
- Noms inexprimables (dossier illisible, gros fichier à caractère de
  contrôle) exclus de l'add par pathspec NUL littéral ; gros fichier jamais
  haché.
- Seam de test `TEST_ADD_DIES` (`#[cfg(test)]`) : 128 une fois / toujours ;
  test du `flush` CLI ; fixture `code-events.v1.json` : un cas ajouté ;
  `events.ts` : `uncertain`, `uncertain_because`, `left_out`.
- Addenda de l'ADR-0124 redatés à la date réelle de leur commit.

### Vingt-deuxième passe (2026-11-02, audit 21)

- Fusion de `feat/code-plan` (798dab002) commitée seule (e4d1071ee),
  addenda de l'ADR-0124 rangés par date.
- `InsideGit` et les dépôts imbriqués comptent comme manques persistants
  (étape partielle, incertaine s'ils apparaissent, jamais rattrapés).
- La marche passe en premier ; son fichier d'ignore va à tout git de
  l'instantané (`Store::shadow`) ; stderr lu jusqu'au plafond puis vidé,
  jamais une erreur (`repo_git::run_capped`) ; un instantané qui échoue
  devient une étape `Complained` sur `.`.
- `Root::survey` garde des noms et rouvre depuis la racine (descripteurs =
  profondeur) ; toute erreur inattendue coupe la marche, dite.
- Bruit : étapes vides et partielles comptées sur une seule
  (`RunTimeline::repeats`), raisons plafonnées à 50 (`more`), `left_out`
  du flux CLI propre à chaque étape et envoyé une fois (`left_out_as`) ;
  `fresh_pending` persisté avec `missed/<run>`.
- Mesures (dossiers en `0o000`, par appel sans changement visible ;
  avant = audit 21) :

| Dossiers | Avant | Après | Raisons, avant → après |
|---|---|---|---|
| 2 000 | 0,55 s | 0,49 s | ~140 Ko par étape → 6,5 Ko au total |
| 6 000 | 1,2 s | 1,47 s | ~425 Ko par étape → 6,5 Ko au total |
| 20 000 | instantané en échec | 12,7 s (enregistré) | → 6,5 Ko au total |

### Vingt-troisième passe (2026-11-02, audit 22)

- **Rewind, deux règles indépendantes** (addendum ADR-0124 du 2026-11-02) :
  (1) un instantané frais et strict, sinon refus `code_timeline_unseen` et
  rien n'est touché ; un échec d'instantané a sa raison `Failed`, distincte
  de `Complained` ; (2) comparer avant d'écrire : un fichier n'est écrasé,
  supprimé ou recréé que si son contenu sur disque (lu par descripteur sans
  suivre de lien, haché comme un blob) est la version du magasin dans
  l'instantané frais (`Store::disk_matches`), sinon `changed_since`.
- Une seule échéance par instantané (portée par fil, `SNAPSHOT_SCOPE`),
  fichier d'ignore propre à chaque instantané ; lecteurs sur une vue
  publiée (`View`) ; `code_timeline_list` en `spawn_blocking` ; au-delà de
  256 dossiers illisibles, regroupement à l'ancêtre commun (`NotAdded`).
- Marche : dossier disparu ou devenu lien à la réouverture = `cut`.
- `repeats` : fusion seulement sans `fresh_pending`, persisté dans
  `missed/<run>`, champ optionnel `repeats` de `step.recorded` (fixture en
  ajout) ; `left_out` d'un événement plafonné à 50 + entrée `more` (raison
  propre `More`) ; `run_capped` tue le groupe à la sortie de git et lit
  ses flux sous échéance.
- Fichiers upstream touchés : aucun hors `src/locales/*.json` (4 phrases).
- Mesures (dossiers en `0o000`, par appel sans changement visible, machine
  chargée ; avant = audit 22, même disposition `h/x…`) :

| Dossiers | Avant : instantané / attente d'un lecteur | Après : instantané / attente |
|---|---|---|
| 2 000 | 0,7 s / 0,49 s | 0,5 s / 0,5 ms |
| 6 000 | 1,47 s (passe 22) / non mesurée | 0,63 s / 0,08 ms |
| 20 000 | 14,0 s / 13,8 s | 1,3 s / 0,3 ms |
| 20 000 à la racine (aucun groupe possible) | non mesuré | 11,2 s / 0,09 ms |

  Rewind de 1 000 fichiers : comparaison seule 0,63 s, rewind entier 100 s
  sous charge, dominé par un `git cat-file` par fichier dans
  `Store::restore` (préexistant, non traité ici).

### Quarante-quatrième passe (2026-11-06, audit 43)

Règle : après un rewind, l'index du magasin tient ce que tient son pas.

- **RW** : `record_rewind` (rewind.rs) applique les mêmes entrées à
  l'index du magasin (`Store::index_with_entries`, shadow_walked.rs, sous
  la garde ; `index_info` partagé avec `tree_with_entries`). Lecteurs de
  l'index alignés : règle de forme, dossiers reconstruits suivis, ajout
  de la marche.
- Essai : `given_back_tests.rs` (RW de l'auditeur).
- Fichiers upstream touchés : aucun.

### Quarante-troisième passe (2026-11-06, audit 42)

Règle : ce qu'un arbre tient n'est jamais caché par un relevé abîmé.

- **R1, forme** : la règle de forme de Q1b (shadow.rs, `snapshot`)
  garde dans la marche tout fichier de l'index (le dernier arbre).
- **R1, rattrapage** : `kept::know_given_back` liste une fois les
  fichiers que le dernier arbre tient sous un dossier rendu
  (`State::caught_known`, `Store::files_under`) ; `kept::catches` les
  exclut du rattrapage (attribution normale par la fenêtre).
- Essais : `given_back_tests.rs` (R1 de l'auditeur, et un fichier neuf à
  côté d'une modification d'un fichier connu au moment du geste).
- Fichiers upstream touchés : aucun.

### Quarante-deuxième passe (2026-11-06, audit 41)

Règle : un dossier rendu à la marche est reconnu par la marche, jamais par
un fichier de contrôle du magasin.

- **T3** : dans `snapshot_as` (timeline.rs), un chemin manqué en
  `InsideGit` au cliché précédent et plus maintenant entre dans
  `caught_up` (Background hors appel, incertain dans un pas d'appel) ; un
  chemin `DiscardStopped` (hors `.`) aussi. Le champ `from_quarantine`
  est retiré.
- Faux de la marche pour les essais : `FAKE_NOT_UTF8` et
  `fake_not_utf8` (confined/fake.rs), car aucun volume macOS ne garde un nom
  non UTF-8 (APFS refuse, HFS+ et FAT réécrivent en `%FF`, mesuré sur des
  images disque).
- Essais : `given_back_tests.rs` (T3, geste avec relevé et témoin
  illisibles, `Complained`).
- Fichiers upstream touchés : aucun.

### Quarante-et-unième passe (2026-11-06, audit 40)

Règle : aucun état du magasin ne gèle le rewind de tout le dossier sans
un geste prévu pour le lever.

- **Ordre** : `finish_discard` retire `<id>.witness-tmp`, puis
  `<id>.witness`, puis `<id>.json` en dernier. Crochet de test
  `FINISH_STOP_AT` entre les retraits.
- **Témoin seul** : `set_aside_strays` (dans `settle_discards`) le
  déplace dans `discards/set-aside/` et nomme une fois sa quarantaine ;
  plus d'entrée sur `.`.
- **Relevé illisible** : `DiscardStopped` exclu de `not_seen` (rewind.rs),
  compté comme manque persistant sur `.` seulement (pas partiels, gardé à
  la reprise par `KeptMissed`), et plus raison ponctuelle sur `.` ; geste
  `Store::set_aside_discard` (CLI `timeline set-aside-discard <run> <id>`,
  commande Tauri desktop `code_timeline_set_aside_discard`, champ
  `discard` de `CodeTimelineRequest`). `<id>.given` porte le nom de la
  quarantaine jusqu'au prochain cliché.
- Essais : `freeze_tests.rs` ; W1 (witness_tests.rs) et JU
  (git_identity_tests.rs) adaptés.
- Fichiers upstream touchés : aucun.

### Quarantième passe (2026-11-06, audit 39)

Règle : une entrée ne part que si elle est encore exactement celle
empreinte, et un témoin ne compte que pour son propre relevé.

- **P1** : `stamp_at` (replace.rs) avant l'empreinte et juste avant le
  retrait ; sinon l'entrée est « changée » (relue, gardée, remise, nommée).
  Crochet de test : `DURING_PRINT`.
- **W** : `witnesses_heard` (même id, relevé présent et illisible) ;
  `stray_witnesses` nommés (`DiscardStopped` sur `.`).
- `finish_discard` retire aussi `<id>.witness-tmp` ; crochet de test
  `WITNESS_TMP_STOP`.
- Essais : `witness_tests.rs`.
- Fichiers upstream touchés : aucun.

### Trente-neuvième passe (2026-11-06, audit 38)

Règle : une mise de côté garde une empreinte, jamais ses octets, et tout
règlement est dit.

- **M** : `replace::Print` (empreinte de blob, ou l'entrée elle-même sans
  octets) ; `Aside` et `Detached` gardent `held` et `ours` en `Print`.
  `print_entry` relit en flux ; `read_entry` seulement pour une entrée
  changée. Pic d'un rewind de 600 Mio : 40 Mio (643 Mio avant).
- **S5, S6** : `settle_all` (rewind.rs) distingue retrait et écriture ;
  rapport `not_settled`, `aside_changed` (report.rs).
- **Q1b** : `discards/<id>.witness` (`write_witness`, `witnesses`,
  `witnessed_by`) ; `journaled_quarantine` accepte aussi le témoin.
- Essais : `print_tests.rs` (identité changée, lien physique, parent
  remplacé par un lien, écriture changée, témoin, pic mémoire dans un
  processus à part).
- Fichiers upstream touchés : aucun.

### Trente-huitième passe (2026-11-06, audit 37)

Règle : toute entrée mise de côté est relue avant qu'aucune ne parte.

- **L** : `SetAside` (rewind.rs) garde toutes les mises de côté ;
  au-delà de 64 descripteurs (`DESCRIPTORS_AT_ONCE`), un lot lâche les
  siens (`Aside::detach`, `Detached`, replace.rs). Le règlement final
  rouvre chaque entrée par son nom et vérifie son identité
  (`Root::settle_detached`, `Settle::Changed` : gardée et nommée).
  Retraits puis écritures sont tous mis de côté avant tout règlement ; les
  écritures bloquées viennent après. Crochet de test : `AT_SECOND_BATCH`.
- **RQ** : `journaled_quarantine` (shadow_nested.rs) remplace l'acceptation
  par la forme du nom ; `has_unreadable_discards` est supprimé.
- **Boucle bloquée** : passe par `SetAside` comme les deux autres.
- `timeline.rs` repassait le plafond : `KeptMissed` va dans
  `timeline/kept.rs` (champs `pub(super)`).
- Essais : `batch_tests.rs` (écriture tardive, 300 fichiers devenus
  dossiers sous 256 descripteurs dans un processus à part),
  `a_folder_shaped_like_a_quarantine_is_never_discarded`.
- Fichiers upstream touchés : aucun.

### Trente-septième passe (2026-11-06, audit 36)

Règle : une quarantaine n'est hors de la marche que pendant le geste.

- **A3** : `settle_discards` termine toujours le relevé, et rend
  `Settled { named, left, unreadable }`. Ce qui reste d'une quarantaine,
  ou une quarantaine ni vidée ni remise, est rendue à la marche et nommée
  (`DiscardStopped` avec son chemin). Le geste qui ne peut ni archiver ni
  remettre le dit (« it now stands at … »).
- **Q1c** : `State::from_quarantine` ; `record_between` attribue ce qui
  est dessous à `Background`.
- **Q1b** : `discards_read` rend aussi les relevés illisibles ; un dossier
  de la forme d'une quarantaine devient alors un `.git` étranger
  (`InsideGit`), retirable par `discard-git`
  (`QUARANTINE_PREFIX`, `has_unreadable_discards`).
- **E** : `kept::EmptyRecord` (différences par étape, `EMPTY_CAP` = 10 000,
  `overflow_from`) remplace `step_empty` ; le rapport dit
  `empty_folders_unknown`.
- L'essai `a_quarantine_that_cannot_be_settled_stays_out_of_the_walk`
  devient `…_is_given_back_to_the_walk`.
- Défaut trouvé en route : un rewind qui retire des milliers de fichiers
  tenait tous leurs descripteurs de mise de côté à la fois, épuisant ceux
  du processus (`EBADF` dans d'autres essais). `apply` règle maintenant
  par lots de 128 (`ASIDES_AT_ONCE`, rewind.rs).
- Mesure : 20 000 dossiers vides, un de plus par appel : relevé d'environ
  2 Ko (1,68 Mo avant), fin d'appel de 0,8 à 0,95 s.
- Fichiers upstream touchés : `src/locales/*.json`,
  `src/components/agent/CodeReviewPanel.tsx`.

### Trente-sixième passe (2026-11-06, audit 35)

Règle : un geste interrompu se règle à l'ouverture suivante, et un dossier
vide de l'étape visée n'est jamais retiré.

- **Q1** : `DiscardRecord` (shadow_nested.rs, `discards/<id>.json` dans le
  magasin), écrit et synchronisé avant le déplacement, réécrit avec
  l'archive. `settle_discards` règle au début de chaque instantané (vide
  depuis l'archive, ou remet à son nom), et nomme (`LeftOutWhy::DiscardStopped`).
  `journal::sides` exclut de la marche les quarantaines listées.
  Points d'arrêt de test : `DISCARD_STOP_AT`.
- **Q2** : `Taken::empty_folders` (calculé depuis la marche),
  `State::step_empty` gardé dans `KeptMissed` seulement quand la liste
  change. Le rewind ajoute ces dossiers à `standing` ; sans relevé, aucun
  dossier n'est retiré.
- **Archive par descripteur** : `ReadRoot::own_identity`,
  `ReadRoot::read_held`, `Root::empty_through` (confined/discard.rs).
- `timeline.rs` repassait le plafond de 2 000 lignes : `hidden_folders` et
  `large_states` vont dans `timeline/kept.rs`.
- Mesure : 20 000 fichiers et 5 000 dossiers vides, 0,81 s par fin d'appel
  (0,72 s sans les dossiers vides).
- Fichiers upstream touchés : `src/locales/*.json`,
  `src/components/agent/CodeReviewPanel.tsx`, `src/lib/code-mode.ts`.

### Trente-cinquième passe (2026-11-06, audit 34)

Règle : la porte P1 tient à travers une reprise du run, et un geste de
suppression dit la vérité.

- **K1b** : `State::step_hidden` (étape → dossiers illisibles ou laissés de
  côté) et `hidden_from`, gardés dans `KeptMissed`. `stood_at` rend
  `Option<bool>` : sans relevé (ancienne version), le fichier va dans
  `late_unproven`, gardé par défaut et défait avec les incertains.
- **G2** : `confined/discard.rs` (`Root::empty_held`,
  `Root::remove_held_file`, `Emptied`). `Store::discard_git` déplace le
  `.git` en quarantaine (`.subrosa-discard-<id>`, `move_entry`), l'archive
  (`keep_blobs` : un seul `git fast-import`), puis le vide par
  descripteur. `Discarded` gagne `kept`, `elsewhere`, `left_at`.
  `take_away_git` et le contournement sont supprimés. Crochets de test :
  `AFTER_QUARANTINE`, `DURING_EMPTY`.
- **Remontée** : `Aside::climb` et `climb_at_most` (replace.rs). Le rewind
  borne chaque suppression aux dossiers absents de l'étape visée
  (`Writing::standing`, `ancestors`).
- **R1** : la note et la carte disent qu'un `git checkout` de la personne
  est défait aussi, et que `--keep-moved-repos` le garde.
- Mesure : `discard-git` de 1 500 fichiers en 0,55 s (39 s avant).
- Fichiers upstream touchés : `src/locales/*.json`,
  `src/components/agent/CodeReviewPanel.tsx`.

### Trente-quatrième passe (2026-11-05, audit 33)

Règle : ce que le rapport nomme, le geste de la personne le défait.

- **F4** : `is_git_entry_path` (shadow_nested.rs) accepte toute variante de
  `git_names::is_dotgit`. `take_away_git` juge « parti » par ce qui reste
  sur le disque.
- **K1** : `State::late` devient `fichier → dossier caché` (`late_under`
  dans `KeptMissed`). `stood_at` exige que le dossier soit dans l'arbre de
  l'étape visée, ou dans son `left_out` (inconnu après reprise : gardé).
- **R1** : `State::repo_moved` (étape → dépôts, gardé dans `KeptMissed`).
  Le rewind défait par défaut et nomme (`moved_repos`,
  `moved_repos_note`) ; `rewind_with(…, keep_moved_repos)`, le drapeau CLI
  `--keep-moved-repos` et `keepMovedRepos` côté Tauri gardent
  (`kept_moved_repo`).
- **IDX** : `git_index::entries` borne `count`, chaque nom (4 096 octets)
  et la somme des noms (min 16 Mio, 8 × le fichier). Le rapport dit
  `unread_index`.
- **D2** : `State::git_origins` (`dev:ino` → `foreign` ou `unknown`) par
  `classify_gits`. `timeline::discard_git` et `Store::discard_git(…,
  confirmed)` ; `--unknown-origin` et `unknownOrigin`.
- **P1** : `Attributor::died` (heure de la mort observée) ;
  `between_at(chemin, ctime)` écarte un processus mort avant le ctime.
- `timeline.rs` passait le plafond de 2 000 lignes : `RewindReport` va dans
  `timeline/report.rs`, `classify_gits`, `git_is_foreign` et `discard_git`
  dans `timeline/origins.rs` (chemins publics inchangés par `pub use`).
- Fichiers upstream touchés : `src/locales/*.json`,
  `src/components/agent/CodeReviewPanel.tsx`.

### Trente-troisième passe (2026-11-05, audit 32)

Règle (décision du pilote) : le rewind ne retire JAMAIS un `.git` de
lui-même. La porte P1 vaut pour les fichiers de travail ; un `.git`
étranger est nommé et retirable en un geste, jamais retiré en silence.

- **Frontière P1** : un `.git` dont l'identité n'est pas celle d'un dépôt
  de la personne (relevé à l'ouverture, ou confirmé) est étranger.
  - Il est nommé `InsideGit`, l'étape est incertaine, et le rapport du
    rewind le dit (`foreign_git`, `foreign_git_note`).
  - Le geste de la personne : `subrosa-code timeline discard-git <run>
    <chemin>` ou la commande desktop `code_timeline_discard_git`
    (`Store::discard_git`). Archive épinglée `runs/<run>/discarded-git/…`,
    puis retrait fichier par fichier (`take_away_git`).
  - Un dépôt trouvé pendant un run n'est jamais appris comme celui de la
    personne (`git_checked`, `prior.is_none()`).
  - Supprimés : `RunGits`, date de naissance, `proves_new`, preuve
    d'absence, archive automatique, `take_back_run_gits`, `removed_git`,
    `git_left`. `holds_rewind` ne prend plus `made`. `GitMovedNew` n'est
    plus produit (gardé pour relire les anciens relevés).
  - `git_on_the_way` ne refuse plus qu'un `.git` illisible sur le chemin.
- **R3b** : le dossier d'un dépôt renommé n'est plus une marque de la
  marche ; seul son `.git` l'est. Le renommage est reconnu par ce `.git`
  dans le dossier qui est le sien. `put_back_renames` (journal, revérif,
  instantané strict, étape `Rewind` observée), puis le rewind normal avec
  l'alias `nom/` ↔ `now/` pour les gardiens. `nested_moved_whole` est
  supprimé. Le fenced root est rouvert après les renommages.
- **A2** : `State::late` (gardé dans `KeptMissed`) liste les fichiers
  rattrapés sous un dossier `NotAdded`, `OverCap`, `Whole` ou `Nested`. Le
  rewind ne les retire jamais (`kept_late`).
- **Alerte 2** : `Attributor::lived` garde les processus suivis à la fin du
  dernier appel ; jusqu'à la fin de l'appel suivant, un changement entre
  appels est `Background`, même si le veilleur a dit `Hand`. Sans suivi,
  c'est la main (jamais défaite).
- **U2, U3** : `Store::repo_states` (lstat de `HEAD`, index, refs) par
  dépôt imbriqué de la personne ; `State::repo_windows` rend incertains
  les fichiers d'un dépôt qui a bougé pendant l'appel (`RepoMoved`).
  `git_index.rs` lit l'index en octets (v2 à v4) ; le rapport dit
  `differs_from_commit`.
- **N5** : `State::large` suit les fichiers `Large` par lstat ; un fichier
  qui part ou change est nommé (`Large`) par l'étape suivante.
- Fichiers upstream touchés : `src/locales/*.json`,
  `src/components/agent/CodeReviewPanel.tsx`, `src/lib/code-mode.ts`,
  `src/test/code-mode.test.tsx`, `src-tauri/tests/shared_commands.rs`
  (commentaire), `src-tauri/src/lib.rs` (une commande desktop).
- **Coût (7)** : l'index du magasin est listé une fois par instantané (au
  lieu de quatre) ; `changed_since_index` ne donne à git que les fichiers
  dont le lstat de la marche (`Survey::stats`) n'est plus celui de l'index
  (`git_index::entries`), hors cas « racy ».
- Mesures (machine jamais au repos, charge 6 à 7) :
  - un dépôt imbriqué de 20 000 fichiers : 1,4 à 2,0 s avant, 0,91 s
    après (16 git par appel au lieu de 22) ;
  - 10 dépôts de 20 fichiers : 0,46 s avant, 0,32 s après ;
  - 50 dépôts : 0,63 s avant, 0,39 s après.
  - Le temps restant (0,76 s par instantané de 20 000 fichiers) : marche
    0,19 s, comparaison à l'index 0,21 s, reste du listage 0,14 s, deux
    listages d'index 0,09 s, `write-tree` 0,06 s. Piste suivante : sauter
    un dossier dont le lstat n'a pas bougé.

### Trente-deuxième passe (2026-11-05, audit 31)

Règle : un dépôt imbriqué est un dossier de fichiers comme un autre ; seul
son `.git` est à part.

- **Architecture : unification.** L'`update-index` du magasin (son propre
  `GIT_DIR`, `GIT_WORK_TREE` et index, git 2.50.1) prend
  `vendor/lib/x.rs` comme blob `100644`, même avec un `.gitmodules` qui
  déclare `vendor/lib`. Seul le dossier lui-même donne un gitlink, et un
  chemin par `.git` est ignoré.
  - La marche entre dans les dépôts imbriqués et leurs fichiers vont dans
    les étapes du dossier : même attribution, mêmes règles de rewind, même
    post-condition.
  - `drop_nested` ne retire plus que les gitlinks (`160000`).
  - `git_on_the_way` lit le `.git` sur le chemin par un `ReadRoot` et
    laisse passer un `.git` connu ou du run.
  - Supprimés : `archive_nested`, `put_back_nested`, les épingles
    `nested/<run>/…`, `NESTED_KEPT_CAP` et `NestedNotKept` (Rust, TS et
    libellé UI).
- **R1** : `RunGits::proves_new` veut une identité jamais vue (y compris
  les `.git` des dossiers sautés ou trop longs) et une naissance
  (`st_birthtime`) après le début de l'instantané complet précédent. Sans
  date de naissance, aucun `.git` n'est retiré. Un nom non UTF-8 n'est
  jamais listé.
- **Écart 2** : `RunGitState.window` note la fenêtre où un `.git` est
  apparu (`call`, `hand`, `background`). Le rewind ne retire que `call` ;
  `hand` va dans `kept_by_hand`, `background` dans `kept_uncertain` (sauf
  `include_uncertain`).
- **R2** : `EXEC_CAP` passe à 4 000, plus `EXEC_PER_FOLDER` (400) par
  dossier git. Les dossiers de la personne d'abord, puis worktrees et
  modules (file `queue`). Au-delà, la marque « non lu »
  `<dossier>/hooks/`.
- **R3** : `Renamed.git` garde l'identité du `.git`, revérifiée juste
  avant `move_entry`. Les renommages viennent après tous les refus, et sont
  écrits dans le journal (`Journal::renamed`, `serde(default)`).
- **E6** : le refus `code_timeline_git_moved` dit où est allé chaque dépôt
  gardé (`Store::moved_from`) et prévient que `confirm-git` adopte le
  `.git` présent.
- Tests adaptés : `tests.rs` (T4, filtre imbriqué), `identity_tests.rs`
  (K2), `nested_record_tests.rs`, `proof_tests.rs`,
  `folder_identity_tests.rs`. Nouveaux : `unified_nested_tests.rs`.
- Compteur de commandes git pour les mesures :
  `repo_git::GIT_COMMANDS` (tests seulement).
- Fichiers upstream touchés : `src/locales/*.json` (2 phrases ajoutées, 1
  retirée).
- Mesures (fin d'appel) : 22 commandes git par appel quel que soit le
  nombre de dépôts (l'audit en comptait 74 avec 10).
  - 1 dépôt : 0,38 s ;
  - 10 dépôts : 0,38 s (audit : 1,66 s) ;
  - 50 dépôts : 0,45 s.

### Trente et unième passe (2026-11-05, audit 30)

Règle : ce qu'un rewind peut rendre d'un dépôt, il le rend ; ce qu'il ne
sait pas rendre, il ne le touche pas et le nomme.

- **E5** : `timeline/shadow_nested.rs` enregistre à part l'arbre de travail
  des dépôts imbriqués de la personne (`archive_nested`).
  - Chaque dépôt a son propre index ; les objets sont ceux du magasin, et
    l'arbre est épinglé `nested/<run>/<clé>/<n>`.
  - L'enregistrement n'est refait que si le `lstat` des fichiers change.
  - Au plus 16 dépôts par instantané ; au-delà, `NestedNotKept`.
  - Une disparition est nommée `GitGone` (étape incertaine).
  - Le rewind remet les fichiers manquants (`put_back_nested`), jamais
    par-dessus ce qui est là, et ne recrée jamais un `.git`.
- **E4, E6 et R** : un dossier de dépôt rencontré sous un autre nom est
  `GitMoved`, sans re-cartographie.
  - S'il est entier, le rewind le remet par `Root::move_entry`
    (`renameatx_np` `RENAME_EXCL`), sinon il refuse.
  - `confirm-git` garde les dépôts dont le nom porte encore un dossier.
- **E1** : `RunGits` prouve l'absence par l'instantané précédent du même
  run (dossiers lus en entier, `.git` rencontrés).
  - Un `.git` prouvé est archivé (`run-git/<run>/<clé>`) et retiré par le
    rewind fichier par fichier (`take_back_git`).
  - Les preuves sont gardées dans `KeptMissed.run_gits`.
- **A2** : `git_on_the_way` refuse par défaut, sauf sous un `.git` prouvé du
  run. `holds_rewind` vaut vrai sauf preuve.
- **H** : le budget « exécuté » couvre les sous-modules, les worktrees et
  `info/attributes`. `grouped` dit toujours la coupe d'un côté ou de
  l'autre.
- Nouveautés dans `confined` : `Survey.listed`, `Root::stat`,
  `Root::move_entry`, `Root::remove_empty_folder`.
- Fichiers upstream touchés : `src/locales/*.json` (2 phrases).
- Mesures (fin d'appel) :
  - 1 dépôt : 0,43 s ;
  - 10 dépôts : 1,14 s ;
  - 50 dépôts (16 enregistrés) : 1,36 s.

### Trentième passe (2026-11-05, audit 29)

Règle : un dépôt créé par le run est l'œuvre du run.

- **D1 et D2** : `Store::prior` est le relevé gelé du run, posé par
  `for_run`.
  - `GitKnown::marks(prior)` (la clôture et la marche),
    `Store::holds_nested` (l'opacité, et la découverte dans `add_walked`) et
    `has_git_on_the_way` (désormais par identité) ne valent que pour les
    dépôts gelés ou confirmés.
  - Un dépôt créé par le run est enregistré et défait. Son `.git` en place
    est nommé `InsideGit`, car git ne peut pas l'enregistrer.
- **D3** : l'imprimeur lit d'abord, avec son propre budget (`EXEC_CAP`,
  1 000), sans coupe, `hooks/`, `config`, `config.worktree` et `commondir`.
  Les racines de premier rang portent la valeur `dir:x:`. Une empreinte
  coupée nomme encore ce que git exécute (`is_executed`).
- **D4** : l'inode du dossier d'un dépôt imbriqué fait partie des marques.
  Rencontré sous un autre nom, ce dossier reste opaque et la clé suit
  (`owner_of_folder`).
- Tests adaptés à la règle (dépôts créés avant le run), dans
  `tests.rs` (T4), `complaint_tests.rs` (F-1), `frozen_tests.rs`,
  `identity_tests.rs`, `git_identity_tests.rs` et `proof_tests.rs`.
- Fichiers upstream touchés : aucun.

### Vingt-neuvième passe (2026-11-04, audit 28)

Règle : rien n'est cru sans preuve, et l'empreinte compte tout ce qu'elle lit.

- **V2** : `GitKnown::checked` est un invariant. L'état est soit une
  identité, soit le fait enregistré « aucun dépôt », soit « non vérifié ».
  Un magasin ancien est toujours non vérifié.
- **A1c** : `NestedGit` garde aussi l'inode du dossier du dépôt. Une
  re-cartographie n'a lieu que sur un renommage prouvé (`renamed_whole`).
  Un dépôt antérieur dont le `.git` est absent reste opaque.
- **DoS** : `Frozen::prior_nested` (lignes `p` et `n`) liste les dépôts
  imbriqués connus à l'ouverture du run. Un dépôt créé par le run est nommé
  `GitMovedNew`, ne bloque pas le rewind, et son dossier est relâché.
- **B et N** : l'imprimeur compte chaque listage, chaque ouverture et chaque
  racine dans le budget, et suit l'échéance de l'instantané. Une empreinte
  coupée donne une seule raison `GitPrintCut`. `grouped` et `changed`
  cherchent la racine par préfixes.
- Mesures :
  - 20 000 `worktrees/` : fin d'appel 0,34 s, `observe` 0,22 s (138 s
    avant) ;
  - 20 000 `modules/` sans `HEAD` : 0,41 s et 0,23 s.
- Fichiers upstream touchés :
  - `src/locales/*.json` : 2 phrases, une remplacée ;
  - `src/locales/backend-messages.json`.
- Fichiers du fork touchés : `council/evidence.rs`, `CodeReviewPanel.tsx`,
  `code-mode.ts`.

### Vingt-huitième passe (2026-11-04, audit 27)

Règle : chaque dossier git a son identité, gardée par dossier dans le
magasin (`git-identities`), relevée une fois et jamais reprise en silence.

- **V2** : `Store::open` lit `git-identities`. Un magasin nouveau relève
  l'identité à travers `.git`, puis la garde. Un ancien magasin sans
  identité, et dont le run n'en a pas gelé, est « non vérifié » :
  `GitUnverified` sur `.git`, étapes partielles, rewind refusé
  (`code_timeline_git_unverified`). `for_run` ne fait que donner l'identité
  gelée d'un run à un dossier qui n'en a pas.
- **Confirmation** : `subrosa-code timeline confirm-git` et la commande Tauri
  desktop-only `code_timeline_confirm_git` (`Store::confirm_git`) relèvent
  l'identité du dépôt et de chaque dépôt imbriqué.
- **W2** : l'identité d'un dépôt imbriqué est relevée à sa découverte.
  Déplacé, il est `GitMoved` et le rewind est refusé, `include_uncertain`
  compris. Renommé en entier, il reste un dépôt. Disparu avec son dossier,
  son identité est oubliée. La clôture tient toutes les identités.
- **W3 et W6** : `timeline/shadow_print.rs` imprime les `modules/` (HEAD
  présent, profondeur 16 au plus), les `worktrees/*`, la cible d'un `gitdir:`
  imbriqué et `objects/info/`. Aucun git n'est lancé. Mesure : 53 entrées
  en 0,83 ms sur ce dépôt.
- **N** : une raison `GitChanged` par dossier git changé. Le détail, 50
  chemins au plus par dossier, va dans les left-out de l'étape.
- **JS** : `confined::ReadRoot` est sans méthode d'écriture. `settle` passe
  par `fenced_root()`. Un test refuse tout autre `Root::open` dans
  `timeline/`.
- Fichiers upstream touchés :
  - `src/locales/*.json` : 3 phrases, 2 retirées ;
  - `src/locales/backend-messages.json` ;
  - `src-tauri/src/lib.rs` : une commande desktop ;
  - `src-tauri/tests/shared_commands.rs` : un commentaire.
- Fichiers du fork touchés : `council/evidence.rs`,
  `CodeReviewPanel.tsx` et `code-mode.ts` (une raison de plus).

### Vingt-septième passe (2026-11-03, audit 26)

Règle : l'identité du dossier git de la personne est relevée une fois, à
l'ouverture du run, jamais relue par le chemin `.git`.

- **G1** : `(dev, ino)` du `.git` et du dossier git relevés à
  l'ouverture du store et gardés avec les règles gelées du run (ligne `g`,
  `Store::for_run`, `timeline/shadow_git.rs`). La marche les reconnaît où
  qu'ils soient (`Survey::own_git`), ne les enregistre jamais et ne descend
  pas dedans. Hors de sa place, le dossier est nommé `GitMoved`. Tout autre
  `.git` est nommé `InsideGit`. Le rewind refuse (`code_timeline_git_moved`)
  et toute écriture passe par `Root::fenced` (`Refusal::RepositoryGit`).
- **C2** : l'arbre de l'étape `Rewind` après une interruption est l'arbre
  précédent plus les seules entrées prouvées (`Store::tree_with_many`).
- **G2** : une empreinte `lstat` de `hooks/`, `info/`, `config`,
  `config.worktree` et `commondir` (dossier git, dossier commun, dépôts
  imbriqués) est prise à chaque instantané. Un changement rend l'étape
  incertaine et la raison `GitChanged` nomme le chemin. Un dossier git qui
  apparaît (un dépôt imbriqué découvert) n'est nommé qu'une fois, par
  lui-même.
- **JU** : le message du journal illisible donne son chemin et dit quoi
  faire (`tr!`, 6 langues). L'action `subrosa-code timeline
  set-aside-journal` et la commande Tauri desktop-only
  `code_timeline_set_aside_journal` déplacent le journal dans
  `rewinds/set-aside/`.
- Les tests de `confined.rs` passent dans `confined/tests.rs`, pour rester
  sous le plafond de 2 000 lignes.
- Fichiers upstream touchés :
  - `src/locales/*.json` : 5 phrases ;
  - `src/locales/backend-messages.json` ;
  - `src-tauri/src/lib.rs` : une commande desktop ;
  - `src-tauri/tests/shared_commands.rs` : un commentaire.
- Fichiers du fork touchés : `council/evidence.rs` (deux raisons),
  `CodeReviewPanel.tsx` et `code-mode.ts` (deux libellés).
- Mesure : empreinte de 22 entrées (worktree lié : dossier git et dossier commun) en 0,18 ms.

### Vingt-sixième passe (2026-11-03, audit 25)

Règle : décider sur l'identité ou sur le fait enregistré, jamais sur la
forme d'un nom.

- **A** : seul le vrai `.git` est exempté, reconnu par son (dev, inode)
  (`is_the_repository_git`). `GIT~1` à la racine est nommé `InsideGit`.
- **C** : le marqueur n'attribue au `Rewind` que les noms dont le journal
  prouve le contenu (`after`).
- **S1** : les temporaires sont reconnus par le journal (`journal::sides`,
  `survey_with`). Seul un journal illisible fait exclure par la forme ; il
  refuse alors le rewind (`code_timeline_journal_unreadable`).
- **D** : le plafond porte sur `MAX_PATH` (1 023 octets mesurés), avec 4 096
  niveaux de sécurité.
- **J** : `journal::settle` règle les journaux par dossier, à chaque
  ouverture et à chaque instantané.
- **K1** : le bit exécutable est conservé (`Old::Executable`).
- **K2** : `RunTimeline::restore_kept` refuse un appel ouvert et un dépôt
  imbriqué.
- Fichiers upstream touchés : `src/locales/*.json` (2 phrases).
- Mesures :
  - marche à 300 niveaux : 0,03 s ;
  - marche à 1 000 et 2 000 niveaux : 0,08 s (arrêt à la longueur de git, nommé) ;
  - rewind de 1 000 fichiers : 2,2 s sous charge.

### Vingt-cinquième passe (2026-11-03, audit 24)

- **Post-condition de l'instantané** : après `update-index`, l'index est
  relu, et tout chemin donné qui y manque est nommé `NotAdded`.
- **Règle `verify_path` de git dans la marche** (`code/git_names.rs`) :
  `GIT~1`, `.git.`, `.git ` et les points de code ignorés par HFS
  deviennent `InsideGit`.
- **Stderr** : un message de git après un `update-index` réussi rend
  l'étape incertaine.
- **Partiel n'est plus incertain** : un manque frais rend l'étape
  partielle. Le rewind par défaut remet ce qui a été vu.
- **Journal du rewind** (`timeline/journal.rs`), avec son rejeu à
  l'ouverture (`with_steps`), un pin `kept/<s>-<uuid>` par contenu gardé,
  et un rapport partiel (`interrupted`) avec son marqueur `Rewind`.
- **Rewind** :
  - les suppressions d'abord, et `refused_reasons` ;
  - la sonde `RENAME_SWAP` du volume (refus `code_timeline_no_exchange`) ;
  - un retour par `rename_at` si `rename_new` est refusé ;
  - la quarantaine Windows par `MoveFileExW` sans remplacement, compilée
    pour Windows dans une caisse à part, jamais exécutée.
- **Versions gardées** : `subrosa-code timeline kept` et
  `timeline restore-kept`, et la commande desktop
  `code_timeline_restore_kept` (sa surface viendra avec C2.3).
- **Marche** : une pile de descripteurs, une profondeur plafonnée à 256,
  et l'étape 0 qui publie son `left_out`.
- **Fichiers upstream touchés** :
  - `src/locales/*.json` (5 phrases) ;
  - `src-tauri/src/lib.rs` (une ligne dans la liste desktop) ;
  - `src-tauri/tests/shared_commands.rs` (un commentaire).
- **Mesures** :
  - la marche passe de 0,68 s à 0,02 s à la profondeur 250 ; à 1 000 et
    2 000, elle prend 0,01 s et nomme le reste ;
  - la post-condition coûte 0,09 s de `ls-files` et 0,14 s de comparaison
    pour 400 000 entrées ;
  - un rewind de 1 000 fichiers prend 1,7 s.

### Vingt-quatrième passe (2026-11-02, audit 23)

- **Rewind, trois règles** (addendum ADR-0124) :
  - (1) instantané strict lu par son `Result` ;
  - (2) comparaison au moment d'écrire, par échange atomique
    (`confined::Root::replace`, `RENAME_SWAP` / `RENAME_EXCHANGE`) ;
  - (3) conservation dans le magasin avant toute destruction
    (`kept_in_store`, épinglé `runs/<run>/kept-<n>`) ;
  - rien de mis de côté n'est supprimé avant d'être relu, inchangé, à la
    fin du rewind (`Aside::settle`) : un `open` doublé par l'échange
    (2 pertes sur 500 sans cela) est rattrapé.
  - Le rewind est sa propre étape (`timeline/rewind.rs`), ses blobs sont lus
    par un seul `cat-file --batch`, et la casse est traitée comme un seul
    fichier.
- **Index alimenté par la marche** (`shadow_walked.rs`) : git ne parcourt
  plus le dossier, `check-ignore` filtre la liste, il n'y a plus ni motif
  ni regroupement. `after_complaint`, `complains_beyond`, `add_all`,
  `add_newly_ignored` et le budget `NEW_FILES_CAP` sont supprimés. Au-delà
  de 400 000 entrées, la marche rend l'instantané `Failed`.
- Échéance posée avant le verrou du magasin (`guard_until`), `gc`
  quotidien sans le verrou, `is_idle` en `spawn_blocking`.
- Test instable des éventails corrigé, mutations sur une copie
  (`_pilot/timeline/mut24.py`).
- Fichiers upstream touchés : `src/locales/*.json` (une phrase).
- Mesures (charge ≈ 8) :
  - rewind de 1 000 fichiers : 2,0 s et 32 gits (avant : 45,6 s) ;
  - 20 000 dossiers verrouillés sous `src/` : 1,3 s par instantané (avant :
    14,0 s) ;
  - 40 000 à la racine : 2,5 s (avant : 11,7 s par git, puis `Failed`).

## Le banc de code (2026-10-24, ADR-0122)

Lot C0.1 du plan Code. Tout est neuf et propre au fork : `scripts/code-eval/`
(Python 3.12 par `uv`, rien dans `package.json`, aucun job de CI : une passe
coûte des crédits), `docs/code-eval.md`, ADR-0122. Aucun fichier upstream
modifié hors des deux entrées de `docs/index.md`.

### Pièges

- **Pas de Docker** : les instances SWE-bench tournent dans des environnements
  `uv` du cache (`~/Library/Caches/subrosa-code-eval/`), installées en mode
  éditable à un chemin fixe, puis clonées (`cp -c`) avant chaque essai. Une
  instance n'entre au banc qu'après validation locale (échoue à la base, passe
  avec le patch de référence) ; les écartées sont dans `tasks/swe-excluded.json`.
- **Un `git commit` déclenche `gc --auto` en tâche de fond**, qui remballe
  `.git/objects` pendant la copie de l'instantané : tous les commits du banc
  passent `-c gc.auto=0 -c maintenance.auto=false`.
- **Django ne se clone pas en entier** sur une connexion domestique (reset à
  mi-chemin) : seul le commit de base est récupéré (`git fetch --depth 1`),
  avec `SETUPTOOLS_SCM_PRETEND_VERSION` pour les dépôts versionnés par tags.
- **litellm 1.106 importe `mcp` dès qu'on lui passe des outils** sans en
  dépendre : il est installé à côté de mini-swe-agent.
- **Un job parallèle = un dossier de données** (`--data-dir`, le CLI prend un
  run à la fois par dossier) qui partage le runtime de l'app par un lien
  symbolique `hermes-runtime`.
- Les JSON figés sont sous `scripts/`, donc vérifiés par Biome : les scripts
  de gel les passent à `biome format`.

## Le retour après une modification, partie environnement (2026-10-24, ADR-0125)

Lot C1.3 du plan Code, moitié environnement : les diagnostics LSP de Hermes et
les chaînes de build et de test du dossier marchent sous le jail Seatbelt,
pour l'app et pour le CLI sans interface (même code,
`src-tauri/src/code/toolchain.rs`). Le formateur et le veto tree-sitter
viendront en addendum de l'ADR-0125 avec le lot suivant.

- `apply_runtime_env` : `PATH` du shell de connexion (lu une fois, 5 s au plus),
  caches npm, pip, uv, Go et un `CARGO_HOME` propre sous `$HERMES_HOME/cache`,
  `CARGO_TARGET_DIR` par dossier de travail, `RUSTUP_HOME` de la personne,
  `RUSTUP_AUTO_INSTALL=0`, une phrase ajoutée au `HERMES_ENVIRONMENT_HINT`.
- `lsp_config_block` : la clé `lsp:` écrite à chaque démarrage, avec le lanceur
  TypeScript (`<data>/code-toolchain/typescript-lsp`, hors des racines
  d'écriture du jail) et le vrai rust-analyzer ou `disabled: true`.
- `start_preinstall` : en tâche de fond, sous le profil du runtime, les
  serveurs épinglés dans `$HERMES_HOME/lsp/subrosa`, journal
  `$HERMES_HOME/logs/lsp-preinstall.log`.
- Mesure gratuite : `scripts/code-eval/lsp_latency.py`, lancé par le test
  ignoré `lsp_latency_under_the_jail` (chiffres dans
  `docs/hermes-code-surface.md`, « Measurements »).

## Les consignes de code par famille de modèles (2026-10-24, lot C1.4)

Une seule source pour ce que l'agent apprend d'une tâche de code :
`src-tauri/src/code/prompts/` (`CODE_PROMPT_VERSION`, aujourd'hui
`code-prompt-v1`). Le style de la famille (`anthropic.md`, `gpt.md`,
`codex.md`, `kimi.md`, `glm.md`, `deepseek.md`, `grok.md`, `generic.md`), les
notes communes (`code.md`), le format de modification (`edit-v4a.md` pour
`openai-gpt-*`, `*-gpt-oss-*` et `*codex*`, `edit-replace.md` pour les autres),
la surface (`app.md` pour le Code mode d'une discussion) et la règle d'arrêt
en dernier (`done.md`, ou `plan.md` pour un run en lecture seule). La famille
se lit sur l'identifiant du modèle (`family_for_model`, table testée sur des
identifiants réels du catalogue : `family-cases.json`, relu par
`src/test/code-prompts.test.ts` contre `website/src/models/snapshot.json`).

- **L'app** : `src/lib/code-mode.ts` ne rédige plus le bloc, il le demande à
  la commande desktop `code_prompt_block`, qui suit le modèle de la session
  (`sessions.model` du `state.db` de Hermes, tenu à jour quand une discussion
  change de modèle), sinon le modèle par défaut d'une nouvelle discussion. Le
  bloc reste côté message, comme avant : le `SOUL.md` est commun à toutes les
  sessions du runtime, et une discussion peut changer de modèle entre deux
  messages.
- **Le CLI** : `render_code_soul` écrit le même bloc dans le `SOUL.md` de son
  home (un run garde son modèle, `--resume` compris).
- **Adapté d'opencode v1.19.4** (`packages/opencode/src/session/prompt/*.txt`,
  MIT, Copyright (c) 2025 opencode ; notice complète en tête de
  `code/prompts/mod.rs`), réécrit pour Sub Rosa : identité Sub Rosa, outils
  réels du runtime (`patch`, `write_file`, `read_file`, `search_files`,
  `terminal`, `todo`). Les tests refusent toute chaîne de
  `repository-hygiene.yml`, « opencode », « June », `apply_patch` et
  `TodoWrite` dans un bloc.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/hermes_bridge.rs` | `apply_runtime_env` après `apply_isolated_hermes_env` et `start_preinstall` après le spawn du dashboard ; `sync_hermes_config` ajoute `lsp_config_block` ; `build_sandbox_profile`, `sbpl_quote`, `sbpl_regex_escape` déplacés tels quels dans `hermes_bridge/sandbox_profile.rs` (le fichier perd environ 170 lignes) ; `mod toolchain_jail_tests` | Réappliquer |
| `src-tauri/src/hermes_bridge/sandbox_profile.rs` | Nouveau (code déplacé) : une section « Toolchains » qui refuse l'écriture de `~/.cargo/bin` et du home rustup, après toutes les permissions | Réappliquer |
| `src-tauri/src/hermes_bridge/headless.rs` | Même environnement, même clé `lsp:`, même préinstallation pour le CLI | Réappliquer |
| `src-tauri/src/hermes_working_dir.rs` | `.cargo/credentials.toml` et `.cargo/credentials` dans `SECRET_STORE_FILES` (lecture et écriture refusées, dossier qui les contient refusé) | Réappliquer |

### Pièges

- **Préinstaller DANS le jail, jamais hors jail dans le home Hermes** : le
  home est inscriptible par un run (liens symboliques plantés), et ici même le
  `node` de la personne (`~/.local/bin/node`) est un lien vers
  `…/xyz.carpediem.subrosa/hermes/node/bin/node`, un fichier qu'un run de
  l'app de prod peut réécrire. Un npm lancé hors jail l'aurait exécuté.
- **Ne jamais rendre `~/.cargo/registry` inscriptible** : ses sources
  extraites sont compilées par les builds de la personne hors jail. Le run a
  son propre `CARGO_HOME` (les crates se téléchargent une fois par home).
- **Le proxy rustup `rust-analyzer` existe partout** et échoue sans le
  composant : `find_rust_analyzer` le résout par `rustup which`, sinon le
  serveur est `disabled: true` (sinon Hermes perd le budget de la première
  modification à le découvrir).
- **Hermes n'utilise que `command[0]`** d'un `lsp.servers.<id>.command`, et
  seulement si le chemin existe : les arguments vont dans le lanceur.
- **typescript-language-server attend 5 s** à la ligne de base d'environ une
  modification sur deux (mesuré, ADR-0125) : c'est Hermes ou le serveur, pas
  un patch géré de plus.
- Le cliquet de `hermes_bridge.rs` n'a pas été abaissé (11 167, le fichier en
  fait environ 10 995) : la marge est laissée aux lots qui fusionnent en
  parallèle.

| `src-tauri/src/lib.rs` | `code::prompts::code_prompt_block` dans la liste desktop de `generate_handler!` | Réappliquer |
| `src-tauri/tests/shared_commands.rs` | préfixe `code::prompts::` déclaré desktop seulement | Réappliquer |

### Pièges

- **Le `SOUL.md` de l'app ne peut pas porter le bloc** : il est global au
  processus. Le bloc de l'app neutralise la note `JUNE_SOUL_LONG_TASKS_MD`
  (« drive it to completion ») pour le Code mode seulement : vérifications au
  premier plan, et la note ne veut jamais dire « chercher plus de travail ».
  Le chat normal n'a pas changé.
- **Ce qui relance un tour fini dans Hermes 0.19** : `agent.verify_on_stop`
  (`agent/verification_stop.py`, actif par défaut sur ces surfaces) renvoie
  jusqu'à deux fois l'agent vérifier quand le registre de preuves
  (`verification_evidence.db`) ne reconnaît pas sa commande de test (un
  `…/venv/bin/python -m pytest` par chemin absolu ne compte pas, `pytest`
  dans l'environnement activé compte). `done.md` dit de lancer la commande
  Verify telle que les notes Workspace l'écrivent. `/goal` ne relance que si
  la personne en pose un ; `max_turns: 200` est un plafond, pas une poussée.
- **Le format n'est pas imposé** : Hermes offre les deux modes de `patch` à
  tous les modèles et aucun réglage ne les filtre (docs/hermes-code-surface.md,
  section 7). Un veto au `pre_tool_call` du plugin reste possible.
- **Mesuré au banc, sans gain établi** (kimi-k2-7-code, 6 tâches de `gate20`,
  une passe, 0,20 $ par tâche ; `scripts/code-eval/results/2026-10-24-kimi-k2-7-code-c14-{before,after}.*`) :
  pass@1 3/6 des deux côtés (pytest-7432 perdu dans une boucle de 50 `patch`,
  term-sqlite-query gagné), coût 1,16 $ → 1,00 $, appels d'outil 828 → 552,
  deux tâches finies seules sous le budget (0,11 $ et 0,08 $). La ligne
  « Edit format chosen per model family » de `docs/parity/code.md` reste
  `partial` tant qu'une passe plus large ne tranche pas (et V4A n'a pas été
  mesuré : aucun modèle GPT au banc).

## Le veto tree-sitter et les outils structurels (2026-10-24, addendum d'ADR-0125)

Lots C1.3 (seconde moitié : le veto) et C1.5 (les outils structurels du MCP
`subrosa_code` ; `run_checks` et le formateur viennent avec leur propre lot).
Le côté arbre syntaxique du service de code vit dans
`src-tauri/src/code/structure/` (desktop seulement) : `parse.rs` (la première
erreur, ligne, colonne, extrait), `search.rs` (recherche et réécriture
ast-grep, aperçu puis application, et `write_all`, le seul endroit qui
écrit), `symbols.rs` (définitions par genre de nœud), `walk.rs` (le
parcours qui respecte `.gitignore`, jamais `.git`, jamais un lien), `mcp.rs`
(l'entrée de `config.yaml`), `mod.rs` (les routes `/structure/*`, les tickets
et les jetons liés à un dossier). Le plugin `subrosa_code.py` gagne un
`pre_tool_call` (`_veto`, `edits_of`) ; le serveur MCP est
`src-tauri/src/hermes/subrosa_code_mcp.py`.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/Cargo.toml`, `Cargo.lock` | `ast-grep-core` et `ast-grep-language` 0.51 (MIT, neuf grammaires par features, le reste éteint), `ignore` et `globset` 0.4, et `toml` 0.8 des checks (déjà au lockfile), cible non mobile | Réappliquer |
| `src-tauri/src/hermes_bridge/builtin_mcp.rs` | les entrées `subrosa_code` (outils structurels) et `subrosa_checks` (C1.5, `run_checks`) après les connecteurs, scripts à côté du serveur studio (`beside`) ; `write_studio_side_scripts` (ex-`write_browser_script`) écrit les trois scripts (navigateur, outils, checks) ; le test des routines exclut les deux serveurs (une routine n'a pas de dossier de travail et n'est jamais un run du Code mode, absents de `CRON_MCP_SERVERS`) | Réappliquer |
| `src-tauri/src/hermes_bridge/headless.rs` | le CLI écrit les deux scripts (outils et checks) dans `<data>/code-cli/mcp/`, hors du home ; `render_code_config` prend les deux entrées, les seuls serveurs MCP du CLI ; `offer_checks` ; tests mis à jour | Réappliquer |
| `src-tauri/src/code/toolchain.rs` | `apply_runtime_env` donne le ticket du dossier (`code::structure::apply_env`) | Réappliquer |
| `src-tauri/src/code/service/mod.rs`, `service/http.rs` | deux ports bornés avant `accept` : celui des plugins (16 connexions, leurs jetons seulement) et celui des outils structurels (24 connexions, dont 4 pour les réclamations, 503 au-delà) ; en-têtes en 2 s depuis `accept`, jeton vérifié avant le corps ; jeton du plugin sur un tube hérité (`SUBROSA_CODE_COORDS_FD`, fd ≥ 200, une ligne ; fichier seulement hors unix) ; chaque jeton lié à son lancement (`SUBROSA_CODE_SPAWN`, dossier, pid de l'enfant et date de démarrage, `spawned`) et un run au lancement de son premier début (`may_act`, reprise quand ce runtime est mort, `forget_run_spawn` à la fermeture des orphelins) ; `/step/begin` reçoit `rewrite_id` et ouvre la fenêtre d'application, `/step/end` la ferme (par son lancement seulement) | Réappliquer |
| `src-tauri/src/code/confined.rs` | lecture confinée bornée (`read_file`), sous-dossier et liste par descripteurs (`folder`, `entries`), `mode`, écriture en deux temps (`Stager` qui partage un descripteur par dossier, `Staged::commit`), `raise_open_file_limit` | Réappliquer |
| `src-tauri/src/code/timeline.rs` | `RunTimeline::while_call_open` (travail sous le verrou du run, seulement tant que cet appel est ouvert), `open_calls`, et `end_locked(…, received)` : une fenêtre fermée sans sa fin rend incertains tous ses fichiers ; tests adaptés dans `timeline/tests.rs` et `tests/code_timeline.rs` (runtime mort : gardé sauf si demandé) | Réappliquer |
| `src-tauri/src/lib.rs`, `src-tauri/src/code/cli/mod.rs` | `confined::raise_open_file_limit()` au démarrage (desktop seulement, et le CLI) | Réappliquer |
| `src-tauri/src/hermes/subrosa_code.py` | `UNFRAMED_MCP["subrosa_code"]` : les quatre outils de lecture ; lecture du jeton sur le tube (`_read_descriptor`, `COORDS_FD_ENV`) ; `_forget_mcp_ticket` au premier appel d'outil ; `rewrite_id_of` et `apply_refusal` (causes : pas de réponse, autre runtime, trop d'appels, hors Code mode) | Réappliquer |
| `src-tauri/src/hermes_bridge.rs`, `hermes_bridge/headless.rs` | `hermes dashboard` lancé par `crate::code::service::spawn(&mut cmd)` au lieu de `cmd.spawn()` : le service note le pid et la date de démarrage de l'enfant, et ferme sa copie du tube, aussi quand le lancement échoue ; dans `hermes_bridge.rs`, un appel renommé : `builtin_mcp::write_studio_side_scripts` (le fichier est au plafond de son cliquet : aucune ligne de plus) | Réappliquer |
| `src-tauri/src/code/commands.rs`, `code/cli/timeline.rs` | `service::forget_run_spawn` après `close_orphans` | Réappliquer |
| `scripts/i18n/rust-sentences.mjs`, `src/test/i18n-rust.test.ts` | exemption des codes `code_structure_*` (messages pour l'agent) | Réappliquer |
| `src-tauri/src/code/prompts/code.md`, `prompts/mod.rs`, `src/lib/code-mode.ts`, `src/test/code-mode.test.tsx`, `docs/code-cli.md` | une ligne sur `structural_search` ; `code-prompt-v3` (les textes des deux lots réunis, voir la fusion ci-dessous) | Réappliquer |

### Pièges

- **`ast-grep-language` panique sur une langue dont la feature est éteinte**
  (`unimplemented!`) : rien hors de `structure/lang.rs` ne construit un
  `SupportLang`, et ajouter une langue veut dire ajouter sa feature.
- **Les outils MCP s'appellent `mcp__subrosa_code__<outil>`** (deux
  soulignés) dans le runtime, donc dans le `tool_name` du plugin. Tous sauf
  `structural_rewrite_apply` n'écrivent rien et peuvent rejoindre
  `UNFRAMED_TOOLS` ; l'application doit rester encadrée, c'est ce qui en fait
  une étape de la timeline.
- **Le ticket se réclame autant de fois que le runtime relance son
  serveur** : la dernière réclamation gagne, le jeton d'avant est révoqué.
  Ce qui protège l'écriture, c'est la fenêtre d'étape : le plugin envoie au
  début de l'appel `mcp__subrosa_code__structural_rewrite_apply` l'`id` de
  l'aperçu qu'il applique (`rewrite_id` de `/step/begin`) ; la fenêtre ne
  s'ouvre que si la session est suivie par un run, pour cet id seulement
  (`structure::open_apply`), et sert une fois (`take_apply`) ; l'écriture se
  fait sous le verrou de ce run tant que cet appel est ouvert
  (`RunTimeline::while_call_open`). Ne pas mettre le jeton dans un fichier.
- **Un fichier déjà cassé n'est jamais refusé**, un fichier nouveau l'est une
  fois (la même modification renvoyée passe). Ne pas durcir l'un ou l'autre
  sans mesurer : la grammaire Bash ne parse pas tout le Bash de ce dépôt.
- **Tout passe par les descripteurs** (`walk::Folder` sur `code::confined`,
  enrichi de `read_file`, `folder`, `entries`, `mode` et `stage`/`commit`) :
  ne jamais rouvrir un fichier du dossier par son chemin dans ce module.
- **Application tout ou rien** : tous les remplaçants écrits à côté, puis
  chaque fichier relu et comparé à l'aperçu, puis les `renameat` ; un échec
  au milieu remet les fichiers déjà renommés. Seul un arrêt brutal entre
  deux renommages laisse un état partiel.
- **Bornes** : 20 s par requête (parcours et parses), une requête qui
  parcourt à la fois par dossier, 64 Mio d'aperçus gardés au total ; deux
  ports, chacun borné avant `accept` (plugins 16, outils 24 dont 4
  réclamations), en-têtes en 2 s, jeton vérifié avant le corps. Sous une
  inondation du port des plugins, le début passe (30 s) et la fin se perd
  (5 s) : une fenêtre fermée autrement que par sa fin (fin de tour,
  runtime mort, expiration) rend incertains tous ses fichiers, nommés
  compris (`end_locked`, `received`), donc jamais annulés à tort ; le veto
  échoue ouvert pendant l'inondation.
- **Jeton du plugin sur un tube hérité** (unix) : `SUBROSA_CODE_COORDS_FD`
  donne le numéro, le plugin lit puis ferme, aucune commande ne l'hérite
  (`close_fds` par défaut). Windows garde le fichier. Chaque jeton est lié
  à son lancement (`SUBROSA_CODE_SPAWN`) et un run au lancement de son
  premier début. Le ticket du MCP est retiré de l'environnement du runtime
  au premier appel d'outil. Le parcours
  garde des noms et rouvre chaque dossier depuis la racine ; une ouverture
  qui échoue marque `truncated`. L'app relève `RLIMIT_NOFILE` au démarrage
  (jusqu'à 10 240).
- **JSONC** : `tsconfig*.json`, `jsconfig*.json`, `.vscode/`,
  `.devcontainer/` et tout JSON qui avait des commentaires ou des virgules
  finales ne sont pas soumis au veto JSON strict. `typeof import("x")` en
  argument de type est masqué avant le parse (trou de la grammaire
  TypeScript épinglée, seule cause de faux refus sur 200 commits).
- **Collecteur i18n** : les messages `code_structure_*` sont pour l'agent
  seul, exemptés explicitement dans `scripts/i18n/rust-sentences.mjs`.
- **Mesures gratuites** : `the_cost_of_the_edit_veto` (coût du veto sur 200
  fichiers du dépôt) et `a_real_runtime_offers_the_structural_tools` (le
  runtime installé, sous son jail, offre les cinq outils), tous deux ignorés
  par défaut ; chiffres dans `docs/hermes-code-surface.md`.

## Le formateur après une modification et les checks du projet (2026-10-24, lots C1.3 et C1.5, addendum ADR-0125)

L'app détecte, le jail exécute. `src-tauri/src/code/checks/` lit le dossier de
travail (fichiers bornés, rien n'est lancé) : checks (`script:test`,
`script:lint`, `script:check`, `script:typecheck` lancés par le gestionnaire
de paquets du `packageManager` ou du lockfile, `make:test|check|verify`,
`cargo:test`, `cargo:clippy`, `pytest`, `go:test`) avec une empreinte
(dossier, commande, définition), et formateur par fichier (biome, prettier,
rustfmt, ruff, gofmt, shfmt, seulement si le projet le configure). Le service
de code répond `/checks/detect` et `/checks/format` pour une session suivie.

- **Formateur** : dans le middleware `tool_execution` du plugin
  `subrosa_code`, dans la première frame de l'appel qui revient, avant
  `/step/end` ; 5 s pour tout l'appel ; le résultat gagne `formatter`,
  `format` et `formatter_error` ; le `CodeEvent` `tool.completed` gagne
  `edit.formatter_error` et `approval.requested` gagne `rule` (optionnels,
  fixture régénérée).
- **`run_checks`** : serveur MCP `subrosa_checks`
  (`src-tauri/src/hermes/subrosa_checks_mcp.py`, outil
  `mcp__subrosa_checks__run_checks`), écrit et déclaré par l'app à côté du
  serveur studio, et par le CLI dans `<data>/code-cli/mcp/`. Le middleware
  `tool_request` du plugin met la détection dans les arguments
  (`_subrosa_checks`), son `pre_tool_call` vérifie qu'ils n'ont pas changé et
  envoie l'exécution à l'approbation de Hermes (`rule_key:
  subrosa_checks:<empreinte>`).
- `CODE_PROMPT_VERSION` passe à `code-prompt-v2` (`code.md` : vérifier avec
  `run_checks`, relire un fichier reformaté ; `done.md` : la commande du
  projet peut être un check de `run_checks`), puis à `code-prompt-v3` à la
  fusion avec le lot structurel.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/lib/agent-chat-runtime.ts` | La description d'une approbation passe par `checkApprovalDescription` (`src/lib/code/check-approval.ts`) : le code `subrosa-check-approval` du plugin devient une phrase traduite | Réappliquer |
| `src-tauri/src/hermes_bridge/toolchain_jail_tests.rs` | Test du serveur des checks sous le vrai profil (`cargo test --offline` d'un crate jouet, scripts npm) ; du lot structurel, le jail ne peut faire aucun lien dur d'un fichier du dehors dans le dossier | Réappliquer |

`hermes_bridge.rs`, `hermes_bridge/builtin_mcp.rs` et `hermes_bridge/headless.rs` : une ligne chacun dans la table du veto ci-dessus, qui décrit l'état réuni des deux lots.

### Pièges

- **`transform_tool_result` tourne après la fin de l'appel** dans le chemin
  séquentiel (un seul enrobage, dans `handle_function_call`) : un formateur
  lancé là écrirait hors de l'étape. D'où le middleware, et le test qui lit
  l'arbre de l'étape (`checks/plugin_tests.rs`) dans les deux formes (un et
  deux enrobages), plus l'essai réel par le `handle_function_call` du runtime
  épinglé (test ignoré `checks_and_formatter_in_the_pinned_runtime`).
- **Un serveur MCP ne reçoit que `PATH`, `HOME`, `TMPDIR`…** : l'entrée passe
  les variables de la chaîne d'outils par référence (`${CARGO_TARGET_DIR}`),
  la liste vient de `toolchain_env` ; une variable non définie reste littérale
  et le script la retire.
- **Les noms d'outils MCP sont `mcp__<serveur>__<outil>`** dans la 0.19
  (mesuré) ; le plugin accepte aussi un seul tiret bas et le serveur
  `subrosa_code` (fusion prévue avec le MCP structurel).
- **rustfmt par l'entrée standard** : sur un chemin il reformaterait aussi
  les modules déclarés par le fichier.
- **« Toujours » survit au redémarrage** par le registre de l'app (voir la
  deuxième passe ci-dessous), jamais par le `config.yaml` du runtime.
- **Formateur du dépôt = code du dépôt** : programme dans le dossier
  (`node_modules/.bin`, `.venv/bin`) ou configuration qui est du code →
  attend l'entrée `format:<nom>` de `run_checks` (règle `subrosa_format:`).
  Jamais de directive `approve` sur `write_file`/`patch` (la première
  directive gagne, elle masquerait le veto tree-sitter).
- **Pas de reformatage hors sujet** : tous les formateurs passent par
  l'entrée standard ; la sortie n'est écrite que si le fichier est nouveau ou
  l'était déjà au format. Le budget de 5 s couvre la question au service et
  les deux passes.
- **Le CLI** : `--approvals checks` (le banc l'utilise) accepte ces deux
  règles une fois et refuse le reste ; sous `deny`, `run_checks` n'est pas
  offert. Un check refusé par la personne ne se contourne jamais.
- **Le verrou du CLI** (`cli/state.rs`) attend `timeline::lock::TRANSIENT`
  avant de se dire tenu : un processus lancé au même instant garde une copie
  du descripteur jusqu'à son `exec` (même cause que le verrou de la
  timeline).
- Hermes refuse d'écrire sous `/private/var` (son « chemin système
  sensible ») : l'essai réel crée son dossier jouet sous `/private/tmp`.

### Deuxième passe (2026-10-24) : les autorisations du runtime sont à l'app

- **Essai F2 (gratuit)** : sous le vrai profil, le jail écrivait `config.yaml`
  (`command_allowlist: ["*"]`, `approvals.mode: off`), `.env`
  (`HERMES_YOLO_MODE=1`), le registre du garde et les plugins ; chacune des
  trois sources suffisait à faire passer `rm -rf ./build` sans question à la
  session suivante (`approvals.mode` est même lu en direct). Le profil se
  termine maintenant par un refus de ces fichiers (`sandbox_profile.rs`,
  `AUTHORIZATION_*`). Coût mesuré : les mutations d'administration envoyées
  au runtime jailé (`config.set`, `mcp.add`, `config.delete`) et la capture
  de secret dans `.env` échouent (suite à faire : les faire écrire par
  l'app) ; « toujours » sur une commande dangereuse tient jusqu'au
  redémarrage du runtime, ce que dit la carte.
- **Registre de confiance** : `code/checks/trust.rs` (`code-trust.json`
  dans le dossier de données de l'app, hors jail), alimenté par
  `code_trust_confirm` quand la fenêtre relaie un « toujours » ;
  `approvals.rs` supprimé, rien n'est repris de l'ancien `config.yaml`.
- **CLI** : sous `--approvals deny`, `run_checks` n'est pas offert
  (`HeadlessOptions::offer_checks`).

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/hermes_bridge/sandbox_profile.rs` | Le bloc qui accordait `config.yaml` au jail devient un refus final : `config.yaml`, `.config_*`, `.env`, `.env_*`, `subrosa-guard.json`, `plugins/` | Réappliquer (décision de sécurité, ne pas reprendre l'ancien droit) |
| `src-tauri/src/hermes_bridge.rs` | Test du noyau inversé (écriture de `config.yaml` refusée), commentaires du test du profil ; l'appel `config_tail` revient à `lsp_config_block`. Aucune ligne ajoutée | Réappliquer |
| `src/lib/hermes-control-plane/use-session-approvals.ts` | `keepCheckAnswer` après la réponse | Réappliquer |
| `src/components/agent/AgentWorkspace.tsx` | La note « toujours » vient de `approvalAlwaysNote` (honnête : jusqu'au redémarrage, ou pour de bon pour un check) | Réappliquer |
| `src-tauri/src/lib.rs`, `src-tauri/tests/shared_commands.rs` | `code::checks::trust::code_trust_confirm` (desktop seulement) | Réappliquer |

### Troisième passe (2026-10-25)

- Refus tenu par le plugin (`_checks_outcome` en `post_tool_call`, blocage
  `terminal` au `pre_tool_call`), registre qui revérifie la carte contre une
  détection fraîche (`trust::verified_rule`), recette Make sur la carte,
  `plugins` prettier à toute profondeur, `rust-toolchain` lu en TOML
  (dépendance `toml = "0.8"`, déjà au lockfile), note « toujours » selon le
  mode. Commentaires de `hermes_bridge.rs` sur `config.yaml` corrigés en
  place (aucune ligne ajoutée).

### Quatrième passe (2026-10-26)

- Tenir un refus arrête la relance naïve de la même commande, ce n'est pas une
  barrière : le jail est la frontière. Découpage `shlex` (guillemets
  respectés), refus lié au dossier, seulement pour un vrai refus de la
  personne, valable pour l'arbre de délégation.
- `rust-toolchain` illisible ou non prouvé sans `path` → rustfmt code du dépôt.
- Carte Make : prérequis directs, et ce qui n'est pas montré est dit.
- Note du mode Full par l'id stocké (`rememberRuntimeSessions` dans
  `use-hermes-gateways.ts`, fichier upstream : Réappliquer).
- Matrice : ligne `run_checks` (partial), `OPEN_CEILING` 39 ; fixture v1 :
  cas d'origine intacts, nouveaux champs dans des cas ajoutés.

### Cinquième passe (2026-10-31)

- Carte Make : toujours un extrait, avec la réserve « Make peut exécuter
  davantage » ; `include`/`load` après n'importe quel blanc.
- Refus : découpe sur les fins de ligne avant `shlex`, départ du dossier
  courant du terminal (`get_session_cwd`), pas de refus sans dossier.

### Sixième passe (2026-10-31)

- Carte Make : toutes les règles de la cible, celle que Make exécute marquée
  `> ` ; sans recette, pas de mot « extrait ».
- Empreinte Make : continuations `\`, `$(wildcard)` et motifs simples ;
  inclusion non résolue → tous les `*.mk` de la racine et un niveau dessous.
- Refus : continuation `\` jointe, corps d'un heredoc ignoré.

### Revue de sécurité de la sixième passe (2026-11-01)

- Refus : `<<` reconnu hors guillemets seulement (ni `<<<`, ni `$(( ))`) ;
  corps du heredoc lu comme commandes quand la ligne lance un shell.
- Empreinte Make : tout include non suivi en entier (variable, chemin hors
  dossier, `~`, `[...]`, joker profond, trop de fichiers) → `unresolved`.
- Carte Make : la recette exécutée passe avant la coupe ; si elle ne tient
  pas, `cut`. `cut` ou `unresolved` : jamais confirmé pour de bon (registre,
  `code_trust_confirm`, bouton « Toujours » masqué, carte qui le dit).

### Fusion des deux lots (2026-11-02, addendum d'ADR-0125)

- **Un seul `pre_tool_call`** (`_pre_tool_call`) : le veto d'abord, puis le
  garde des checks, chacun dans son `try` ; un garde qui lève bloque
  `run_checks` (le runtime l'aurait laissé passer), le veto reste ouvert.
  Enregistré avant le middleware.
- **Le formateur dans l'étape** : première frame de l'appel qui revient,
  avant `/step/end` (inchangé ; `checks/plugin_tests.rs` lit l'arbre de
  l'étape). `structural_rewrite_apply` n'est pas reformaté.
- **`/checks/*`** : port des plugins et jetons liés au lancement
  (`may_act`, comme une fin).
- **Un seul `_ask`** dans le plugin (le second masquait le premier), message
  du journal choisi par l'appelant ; `MAX_REFUSED_NEW` (veto, 256) séparé de
  `MAX_REFUSED` (refus des checks, 64), qui se masquaient aussi.
- `CODE_PROMPT_VERSION` passe à `code-prompt-v3` : `code.md` et `done.md`
  portent les lignes des deux lots.
- **Test du formateur lent** (`a_failed_missing_or_slow_formatter_never_breaks_the_edit`) :
  il chronométrait tout l'appel ; sur la base réunie, le début et la fin
  d'étape coûtent chacun environ 0,4 s (instantané de la timeline, git sous
  son profil Seatbelt), hors du budget du formateur. Il chronomètre
  maintenant `_after_edit` (question au service et deux passes), toujours
  sous 5,2 s.

## Les garde-fous du run (2026-10-31, lot C1.6, addendum d'ADR-0124)

Trois garde-fous pour un run de code, dans l'app comme dans `subrosa-code` :
une répétition refusée, un plafond en dollars qui termine le tour sur une
réponse, et la sortie complète d'un outil que Hermes a gardée dans un fichier.
Tout vit dans `src-tauri/src/code/guard/` (règles, routes `/guard/*` du
service de code, commandes desktop `code_run_guard`, `code_run_set_budget`,
`code_full_output`), dans le second fichier du plugin `subrosa_code`
(`src-tauri/src/hermes/subrosa_code_guards.py`, installé comme `guards.py`
à côté de `__init__.py`), et côté app dans `src/lib/code/guards.ts`,
`src/components/code/{RunGuards,FullOutput}.tsx` et
`src/styles/code-guards.css`. Le contrat `CodeEvent` gagne `loop.detected`,
`budget.reached`, `tool.output_saved` et le champ `remaining` de
`run.finished` (ajouts dans le schéma 1, fixture complétée sans rien
modifier). Pas de migration : `code_runs.budget_usd` et `spent_usd`
existaient. Banc gratuit : `src-tauri/tests/code_guards_cli.rs` (ignoré,
modèle joué par `tests/fixtures/code_guard_backend.py`).

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/components/agent/AgentWorkspace.tsx` | Les lignes d'outil (`AgentToolDisclosure`, `AgentToolPartRow`, leurs icônes et le chrono) sortent dans `src/components/agent/AgentToolRow.tsx`, qui ajoute « Voir la sortie complète » ; huit imports d’icônes partent avec elles | Réappliquer (déplacer, ne pas recopier) |
| `src-tauri/src/lib.rs` | `code::guard::commands::code_run_guard`, `code_run_set_budget`, `code_full_output` dans la liste desktop | Réappliquer |
| `src-tauri/src/hermes_bridge/guard.rs` | `config_block` ajoute `crate::code::guard::CONFIG_BLOCK` (`tool_loop_guardrails` aux valeurs amont, arrêts durs coupés) ; le test du rendu le suit | Réappliquer |
| `src-tauri/tests/shared_commands.rs` | Préfixe desktop `code::guard::` | Réappliquer |
| `src-tauri/src/carpe_diem/{cache_stats,stream_usage}.rs` | `usage_missing_streams` : un flux lu jusqu'au bout sans usage (rail sans usage) compté à part d'un flux coupé | Réappliquer |
| `file-size-ratchet.json` | Cliquet d'`AgentWorkspace.tsx` abaissé à 11 721 | Réappliquer |

### Pièges

- **Hermes compte les échecs identiques, pas les succès identiques** : ses
  garde-fous (`agent/tool_guardrails.py`) ne voient ni la même commande qui
  réussit dix fois, ni un appel qu'un plugin a refusé. D'où la règle de
  l'app, consécutive (« test, correction, test » n'est pas une boucle).
- **Un plugin ne peut pas terminer un tour** : il refuse l'appel ; le CLI
  et l'app interrompent (`session.interrupt`) et orientent (`session.steer`).
  Dans l'app c'est Rust (`code/guard/act.rs`) qui le fait, par son propre
  client gateway, conversation affichée ou non (la session vivante se
  retrouve par `session_key` dans `session.active_list`).
- **Après une compression, la session vivante change d'id** : l'app cherche
  la chaîne de la session du run (dernier id rapporté, ses parents, la
  racine) dans `session.active_list`, préfère celle « working », et
  journalise une session introuvable (et une passerelle en échec à part).
  `session.interrupt` vide le message en file de la personne : le plugin lit
  `queued_prompt` dans `tui_gateway.server` (même processus) et une carte
  ne le dit que si un message attendait vraiment.
- **La relecture de fond de Hermes** (`background_review.py`, tous les ~10
  tours) partage l'id et la plateforme de la session : le plugin la
  reconnaît au `_thread_tool_whitelist` qu'elle seule pose, et l'exclut
  comme un sous-agent (ni nouveau tour, ni complétion comptée).
- **L'estimation compte le cache** : ce que la requête précédente de la
  session envoyait est compté comme lu du cache, au tarif du cache (sinon le
  plafond de 2 $ arrêtait un run ordinaire).
- **Les refus après le budget se comptent par complétion** (l'`api_request_id`
  de `pre_tool_call`), pas par appel : trois lectures en parallèle font un
  refus.
- **`session.steer` arrive comme « out-of-band user message »** collé au
  prochain résultat d'outil : c'est voulu, l'agent le lit avant sa prochaine
  complétion.
- **Le fichier gardé est sous le `$TMPDIR` de l'app**, hérité par le runtime,
  pas sous son home : le nom se recalcule depuis l'id d'appel (règle
  `_safe_result_filename`, testée), jamais depuis le texte.
- **Le prix de l'app est une estimation** (jetons × table de l'opérateur,
  comme le panneau d'usage) ; le CLI lit le coût facturé par l'opérateur.
  Un modèle sans prix n'arrête pas un run de l'app ; il arrête le CLI.
- **Les cartes n'existent qu'en Code mode** : une conversation ordinaire n'a
  pas de run suivi, le service répond « allow » et seuls les garde-fous de
  Hermes s'appliquent.
- **Sur le rail `/router` (défaut), le flux n'a pas d'usage** : le backend
  retire `stream_options`. Le CLI pointe donc son propre backend sur `/v1`
  (`catalog_base_url_of`, routage au meilleur prix perdu pour ces runs) et
  s'arrête à la première complétion sans usage ; l'app, dont le sidecar sert
  toutes les conversations, estime (caractères / 4, affiché « ≈ », marqué
  `estimated`). Ce que Carpe Diem devrait fournir : addendum d'ADR-0124.
- **Les arrêts durs de Hermes restent coupés** (valeurs amont écrites) :
  allumés, ils arrêtaient « tester, corriger, retester » (compte sur le tour,
  remis à zéro seulement par un succès du même appel).
- **`hermes-guards/` est une copie vendorisée** de quatre fichiers du runtime
  épinglé (MANIFEST sha256, vérifiée contre l'installé) : les tests du garde
  tournent en CI sans le runtime.

### Fusion avec le plan Code (2026-11-02, addendum d'ADR-0124)

- **Un seul `pre_tool_call`** dans `subrosa_code.py` : les garde-fous du run
  d'abord (`guards.check_call`, ils refusent l'appel quel que soit l'outil :
  ni parse ni approbation d'un check dépensés pour un appel qui ne tournera
  pas, et une modification refusée par le veto puis répétée reste une
  répétition), puis le veto, puis la garde des checks, chacun dans son
  `try`. Garde-fous et veto échouent ouverts, la garde des checks fermée
  pour `run_checks`. `guards.py` n'enregistre plus de `pre_tool_call` (le
  test du plugin le vérifie) ; ses observateurs (`pre_api_request`,
  `post_api_request`, `post_llm_call`) restent les siens.
- **Routes `/guard/*`** : port des plugins (borné à 16) et `may_act` comme
  une étape (`/guard/check` compte comme un début, l'usage et la sortie
  gardée non). Sans timeline (run en mode plan, timeline qui n'a pas
  démarré), le run est lié par son id au premier lancement qui agit dessus
  (`service::may_act_on`, sans dossier à comparer). Un autre runtime reçoit
  `tracked: false`, `allow`.
- **Un journal par raison** (`_warn`) : la limite d'un avertissement par
  minute était commune à tout le plugin ; les garde-fous passant les
  premiers, leur « service indisponible » taisait « the edit is not
  checked » du veto (`the_plugin_vetoes_a_breaking_edit_and_fails_open`
  tombait, cause mesurée dans son journal). La limite est maintenant par
  message.
- **`/guard/nothing` reste un 404** : seules les trois routes du garde
  (`check`, `usage`, `output`) passent par sa liaison.
- **Aucun nom de niveau module en double** dans les quatre scripts Python du
  plugin et des MCP (script `ast` de la fusion ; seuls restent des
  re-liages voulus : `UNFRAMED_TOOLS | …`, `_state` sous son propre test,
  `import urllib.error` puis `urllib.request`).
- Fixture `code-events.v1.json` : union, les cas des checks passent après
  ceux des garde-fous (leur `seq` suit leur rang, contenu inchangé).
  `OPEN_CEILING` 36 (compte réel de la matrice réunie).

## Règles de code (lot C3.1, 2026-11-02, ADR-0126)

- **Moteur** : `src-tauri/src/code/rules/` (nouveau, desktop). Règles
  `allow`/`ask`/`deny` sur (outil, motif), sources défauts de l'app <
  réglages de la personne (`code-rules.json` dans le dossier de données,
  hors jail, à côté de `code-trust.json`) < fichier du projet
  (`.subrosa/rules.json`, jamais lu avant la confiance du projet, C3.2, et
  la carte le dit). La dernière règle qui correspond gagne ; entre les
  commandes d'une ligne, la plus restrictive. Les trois réponses sont
  `connectors::policy::Rule`, reprises telles quelles.
- **Shell** : `tree-sitter` et `tree-sitter-bash` nommés directement dans
  `Cargo.toml` (mêmes versions que celles qu'`ast-grep-language` compilait
  déjà : rien de neuf à compiler). Ce qui ne s'analyse pas demande toujours
  (`eval`, `sh -c "$x"`, shell sur son entrée, `source`, fonction, alias,
  nom calculé, `sudo`, variable qui change le programme, `git -c`, `sed`
  `w`/`e`, chemin calculé, `.git` ou racine écrits). PowerShell non lu.
- **Plugin** : `_rules_gate` est la quatrième porte de l'unique
  `_pre_tool_call` (après garde-fous, veto, checks : un `ask` placé avant
  masquerait leurs refus). Échec fermé pour `terminal`, `execute_code`,
  `process` (carte « unverified ») ; ouvert pour les outils de fichiers.
  Route `POST /rules/decide` sur le port des plugins, `may_act` comme
  `/guard/check` ; un autre runtime reçoit `ask`. Le service sait qu'un
  lancement est sous jail quand son programme est `sandbox-exec`
  (`Spawn::jailed`).
- **« Toujours »** : la carte montre les règles proposées (BashArity), la
  personne peut les modifier ; l'app les garde (`code_rules_keep`, avec la
  demande comme exemple `match`, refus si l'édition ne la couvre plus) et
  le runtime reçoit `once`.
- **Porte P3** : corpus `src-tauri/tests/fixtures/code-rules/corpus.json`
  (300 commandes) dans `code::rules::corpus_tests` ; générateur gardé hors
  dépôt (`.worktrees/_pilot/rules/make_corpus.py`).
- Pas de migration : le numéro 084 réservé reste inutilisé.
- **Revue de sécurité (2026-11-02, addendum d'ADR-0126)** : un « autoriser »
  ne décide que ce que le moteur comprend entièrement. `rules/schema.rs`
  (options sans danger par commande, abréviations getopt_long, options
  dangereuses nommées, mots calculés, jokers et entrée de xargs en
  plancher) ; `paths.rs` résout les liens composant par composant avant
  `..` ; une commande sans schéma n'est comprise que si la règle de la
  personne écrit ses options. Section « evasions » du corpus (86) et deux
  tests de propriété ; la liste dangereuse est lue avant la liste sûre.
- **Décisions du coordinateur (même jour)** : jokers développés sur le disque
  (préfixe sûr seulement, 1 000 au plus, chaque résultat jugé et résolu),
  `echo` lu comme du texte, `sed -i` seulement là où BSD et GNU lisent la
  même chose (le plugin envoie `PATH`). Porte : 3,0 %, cliquet 5. Sous Windows, échec fermé aussi pour les outils de fichiers.
- **Passe 3 (audit indépendant 3/10, 2026-11-02, troisième addendum
  d'ADR-0126)** : plus de listes noires. Grammaire positive de l'arbre
  (`rules/grammar.rs`, octets non couverts, aucune autorisation implicite,
  liste blanche de variables justifiée, `set` et variable de boucle) ;
  un seul lecteur d'options avec des rôles (`rules/schema_roles.rs`,
  rôle inconnu = le plus strict ; `WRITERS` et compagnie supprimés) ;
  `.git` à toute profondeur, sans casse ; lecteurs stricts de sed et awk ;
  `deny` par identité ; « toujours » et « cette session » gardés par l'app
  (`rules/session.rs`), le plugin vide la mémoire d'approbation du runtime
  pour ses clés ; sans coordonnées, le plugin demande ; l'instantané
  d'environnement du terminal (`export -p`) est lu par le plugin. Preuve :
  oracle différentiel avec le vrai `/bin/bash` 3.2 (`rules/oracle_tests.rs`,
  3 240 lignes, 0 divergence). Porte : 300 + 100 (sémantique de bash),
  3,2 %, cliquet 6. Hors lot : prison et `.git` (C2.5).
- **Passe 4 (re-audit 5/10, 2026-11-03, quatrième addendum)** : un dépôt git
  sous un autre nom. Les options qui désignent le dépôt demandent, et
  `safe.bareRepository=explicit` est posé dans l'environnement de chaque
  runtime par `code/git_env.rs`, appelé depuis `code::service::apply_env`
  (aucune ligne de `hermes_bridge.rs` touchée). « Cette session » : carte
  à identifiant unique liée à sa session, raisons gardées avec la clé.
  Instantané d'environnement à échec fermé, base prise par
  `init_session` (enveloppé par le plugin). Interpréteur sur l'entrée,
  `TZ`/`LANG`/`LC_*`, `shasum -c`. L'oracle lit les refus du sandbox dans
  le journal unifié et force les branches.
- **Passe 5 (troisième audit 5,5/10, 2026-11-03, cinquième addendum)** : un
  fichier a autant de noms que le disque lui en donne. La source d'un lien
  physique (`ln` sans `-s`, `cp -l`) est écrite ; une écriture dans un
  fichier à plus d'un lien demande (`hard_linked`) ; `core.fsmonitor=false`
  forcé en profondeur dans `code/git_env.rs` ; un here-document finit
  seulement sur son délimiteur seul. L'oracle parcourt chaque chemin de
  la ligne (une issue par programme). Le projet du corpus a un dossier
  `shared`.
- **Passe 6 (quatrième audit 5,5/10, 2026-11-04, sixième addendum)** : le
  type d'un lien vient de la lecture du schéma (`Reading::link`), plus de
  second lecteur d'options (`creates_symbolic_link` supprimé, scripts sed
  et awk lus par le schéma, test qui interdit une lecture d'options dans
  `decide.rs`). Une copie dans un dossier est jugée sur les fichiers
  qu'elle remplace (plafond 1 000). L'oracle : boucles, couverture
  partielle comptée, projet restauré avant chaque essai, écritures vues
  par essai, deux mondes en parallèle.
- **Passe 7 (cinquième audit 8/10, porte franchie, 2026-11-05, septième
  addendum)** : les dossiers sur le chemin d'une copie jugés, `$'\ '`
  demande, l'oracle échoue sur une couverture partielle, voit `.git` avant
  la restauration, énumère les suites d'issues sur trois tours et tourne
  sous bash 3.2 et bash 5.3 (`SUBROSA_ORACLE_BASH`, bash 5 installé par
  Homebrew). C2.5 reste le risque principal, écrit dans l'ADR et la
  matrice.
- **Passe 8 (sixième audit 6/10 retenu, 2026-11-05, huitième addendum)** :
  `.*` donne aussi `.` et `..` comme sous bash 3.2 (le bash du runtime sur
  macOS) ; les règles jugent l'union des deux bash (`Context::glob_skips_dots`
  à `false`), l'oracle attend les mots du bash qu'il lance (mesuré par
  `shopt -q globskipdots`). Le générateur (v5) porte une famille par écart
  connu entre bash 3.2 et 5, les boucles voient leur issue changer jusqu'au
  cinquième appel. Oracle rapide (environ 300 lignes, tous les bash de la
  machine, moins d’une minute) dans chaque `cargo test` ; oracle complet en
  `#[ignore]`, lancé à la main (commandes dans l'ADR) et chaque semaine sous
  Linux (`code-rules-oracle.yml`, bubblewrap, refus non observés là-bas).
- **Passe 9 (septième audit 9/10, 2026-11-06, neuvième addendum)** : sous Linux,
  chaque dossier de programmes est couvert de pièges (`rules/oracle_jail.rs`)
  sauf bash, `sh`, `env`, `nice`, `nohup` ; un piège déclenché et un bash qui
  sort en 126 ou 127 sont des divergences. Jamais exécuté sous Linux : le
  premier lancement de `code-rules-oracle.yml` se fait à la main après la
  fusion dans `main`. Les mutations échouent sur un motif introuvable.
- **Passe 10 (huitième audit 9,5/10, 2026-11-06, dixième addendum)** : sous
  `bwrap`, plus rien d'inscriptible hors du monde (dossiers masqués par un
  dossier vide en lecture seule, `/dev/shm` aussi, `/dev` remonté en lecture
  seule). Limites écrites (bibliothèques, `ld.so`, `/proc/*/exe`), couvertes
  par le moteur et le couloir macOS. Mode témoin `witness: true` du workflow,
  à lancer à la main après la fusion, avant l'oracle complet.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/components/agent/AgentWorkspace.tsx` | La description de la carte d'approbation passe par `ApprovalDescription` (`components/code/RuleApproval.tsx`), qui réexporte `approvalAlwaysNote` : même nombre de lignes | Réappliquer |
| `src/lib/agent-chat-runtime.ts` | `rememberRuleApproval`, `ruleApprovalDescription`, `ruleApprovalAllowsAlways` à côté de ceux des checks | Réappliquer |
| `src/lib/hermes-control-plane/use-session-approvals.ts` | Le runtime reçoit `runtimeChoice` (`once` pour le « toujours » et le « cette session » d'une règle), puis `keepRuleAnswer` | Réappliquer |
| `src/locales/*.json`, `src/locales/backend-messages.json` | Les raisons des règles de code (passe 3) dans les six langues | `pnpm i18n:extract` puis traduire |
| `src/test/hermes-session-hooks.test.tsx` | Cas « toujours » d'une règle : `once` au runtime, règle éditée gardée | Réappliquer |
| `src-tauri/src/lib.rs`, `src-tauri/tests/shared_commands.rs` | `code::rules::commands::code_rules_keep` (desktop seulement) | Réappliquer |
| `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` | `tree-sitter = "0.27"`, `tree-sitter-bash = "0.25"` (section desktop) | Réappliquer |

## Confiance du projet (lot C3.2, 2026-11-06, addendum d'ADR-0126)

- **Module** : `src-tauri/src/code/trust/` (nouveau, desktop) :
  `inventory.rs` (ce qu'un dossier apporte, lu par `code::confined::ReadRoot`
  sans suivre de lien, fichier ordinaire, 256 Kio, bornes de fichiers,
  d'octets et d'éléments ; empreinte SHA-256 du contenu ; seuls les réglages
  de `.git/config` qui exécutent comptent), `store.rs`
  (`code-project-trust.json` dans le dossier de données, à côté de
  `code-rules.json`, refus d'écrire dans le dossier concerné), `mod.rs`
  (`granted`, la seule question ; `instructions_note`), `commands.rs`
  (`code_project_trust_status`, `code_project_trust_decide`, desktop
  seulement), `tests.rs` (gardes), `gate_tests.rs` (porte P3, dépôt piégé).
- **Règles** : `RuleSet::assemble` lit `.subrosa/rules.json` seulement par
  `trust::granted`, depuis les octets hachés (`assemble_trusting`,
  `answer_trusting` pour les tests) ; la carte porte `project_rules_read`.
- **Instructions** : affichées, marquées « non approuvées »
  (`prompts/untrusted.md`, ajoutée au bloc Code mode avant la règle d'arrêt ;
  `CODE_PROMPT_VERSION` passe à `code-prompt-v4`). Hermes les injecte depuis
  le dossier de travail ; `HERMES_IGNORE_RULES` retirerait aussi `SOUL.md`.
- **Carte** : `src/components/code/ProjectTrust.tsx`,
  `src/lib/code/project-trust.ts`, `src/styles/code-trust.css`, à côté des
  boutons du mode Code (en attendant la barre de run de C2.x).
- **Revue de sécurité (même jour)** : aucun nom lu sur le disque n'entre
  dans le prompt (noms fixes, fichiers de `.cursor/rules` comptés) ; un nom
  avec un caractère de contrôle rend l'inventaire incomplet ; les noms sont
  comparés comme APFS les compare (`inventory::fold`, Unicode normalisé puis
  minuscules) sur toutes les plateformes, chaque variante listée sous son
  genre.
- **Passe 2 (audit indépendant 3/10, 2026-11-07, addendum du jour)** : la
  porte vaut pour ce que le runtime exécute de lui-même. Le runtime démarre
  dans `hermes_home/workspace` et reçoit le dossier par `TERMINAL_CWD`
  (`code/trust/runtime.rs`, pour l'app et le CLI) ; `agent.environment_probe:
  false` rendu ; git désarmé par l'environnement dans un dossier non approuvé
  (`code/git_env.rs::apply_untrusted` : hooks, filtres, pilotes,
  `GIT_ATTR_SOURCE` à l'arbre vide du bon format) ; LSP coupé hors confiance ;
  `HERMES_ENABLE_PROJECT_PLUGINS` retiré ; runtime relancé quand la confiance
  du dossier change. Règles `sandboxed` (décision 9) seulement après l'accord,
  carte « untrusted ». Inventaire : noms demandés au disque (identité), liens
  suivis dans le dossier et hachés, dossiers de config en lien et `include`
  git = incomplet, `.hermes.md` des parents et `.git` parent/worktree lus,
  toutes les règles `allow` montrées (la plus large d'abord), rien coupé,
  caractères Cc/Cf = incomplet. Note : dans tout dossier non approuvé, échec
  fermé (Rust et TS), liée à l'empreinte du début de la conversation.
  `granted` rend les octets hachés. CLI `--trust-folder` (le banc le passe).
  Essais : `code/trust/runtime_tests.rs`, `tests/code_trust_cli.rs` (vrai
  runtime, modèle joué `obey`, ignoré). `code-prompt-v5`.
- **Passe 3 (second audit 4/10, 2026-11-09, addendum du jour)** : dans un
  dossier non approuvé, le runtime reçoit `GIT_DIR=/dev/null` (git ne trouve
  aucun dépôt, ne lit rien de sa config) ; le désarmement clé par clé et
  l'analyseur de `.git/config` écrit à la main sont supprimés ; la config est
  listée par git lui-même (`jailed_git::list_config`, `--includes`, sous-modules,
  `config.worktree`) pour l'inventaire et la carte. Linter après écriture de
  Hermes : écrire un `.ts` demande avant l'accord (`folder_linter`), toolchains
  épinglées (`RUSTUP_TOOLCHAIN`, `GOTOOLCHAIN=local`, nom de fichier asdf).
  `git --attr-source` demande ; un `PATH` de terminal avec une entrée relative
  fait demander ; `compose_path` ne garde aucune entrée relative (tous modes).
  `code-prompt-v6`. E2E : variantes B1, B4 et `tsc` piégé.
- **Passe 4 (troisième audit 5/10, 2026-11-09, addendum du jour)** : le
  crible `code/trust/sieve_tests.rs` (ignoré) dérive de `rules/defaults.rs`
  chaque exemple `allow` valable avant l'accord, le lance sous la prison du
  CLI dans un dossier qui arme tous les vecteurs connus, et échoue si un
  témoin apparaît. Mis derrière l'accord : `yarn --version`, `pnpm --version`,
  `pnpm -v`, `pnpm ls`, `cargo tree`, `cargo metadata` avec dépendances
  (`--no-deps` reste permis). Environnement non approuvé (en profondeur) :
  wrappers cargo vides, `YARN_IGNORE_PATH`, `*_config_ignore_pnpmfile`,
  corepack sans `packageManager` ni URL. `agent.coding_context: off` avant
  l'accord (plus de « Status: clean ») ; la note dit que git n'est pas
  disponible ; le CLI, qui ne la donnait pas, l'écrit dans le `SOUL.md` du
  run (`--trust-folder`). `code-prompt-v7`.
- **Passe 5 (quatrième audit 7/10, 2026-11-10, addendum du jour)** : le
  terminal d'un runtime non approuvé source en dernier une garde
  (`plugins/subrosa_code/untrusted_path.sh`, écrite avec le plugin, nommée par
  `terminal.shell_init_files`) qui ne garde du `PATH` que les entrées absolues
  hors du dossier ; `decide::SHELL_LINTERS` remplace la liste `.ts` à la main,
  comparée par test à `LINTERS` de Hermes épinglé ; une écriture `.js`/`.rs`/
  `.go` demande si le `PATH` envoyé trouve un programme du dossier ;
  `cargo --version` et `rustc --version` derrière l'accord ; crible avec
  profil hostile et vrai `write_file` de Hermes ; « Trust this folder » sur la
  carte de demande, pour le seul dossier du mode Code de la conversation
  (jamais un chemin de la carte ; `code_project_trust_decide` vérifie le
  `sessionId` contre `code_review::session_folder`, chemins canonisés) ; workflow `trust-sieve.yml` (à la demande, sans artefact,
  jamais lancé).
- **Passe 6 (cinquième audit 7,5/10, 2026-11-10, addendum du jour)** :
  inventaire de tous les lanceurs de Hermes épinglé dans l'addendum ; le
  runtime non approuvé reçoit un `SHELL` qui est une enveloppe de Sub Rosa
  (`plugins/subrosa_code/zsh` et `bash`) : le vrai shell, ses fichiers de
  démarrage, puis la garde, puis la commande `-c` ; avant l'accord, une
  commande d'arrière-plan dont le `SHELL` n'est pas l'enveloppe a un `PATH`
  inconnu et demande (aucune sonde ne lance le shell) ;
  crible de l'arrière-plan par le vrai `spawn_local` ; outil `git_read` du
  MCP `subrosa_code` servi par `jailed_git` (`code/structure/git_view.rs`,
  route `/structure/git`), qui ne montre jamais le contenu d'un fichier
  secret (table `path_confinement`, pathspecs `:(exclude)`, filtrage de la
  sortie, révisions limitées aux commits) ; note `code-prompt-v8` ; CI
  épinglée.
- **Passe 7 (sixième audit 7,5/10, 2026-11-11, addendum du jour)** : la
  garde vaut pour chaque shell : elle vide d'abord ce que les fichiers de
  démarrage laissent agir (pièges, fonctions, alias, crochets `chpwd`,
  `PROMPT_COMMAND`, `BASH_ENV`), puis rend `PATH` en lecture seule ; le
  `PATH` gardé commence par des cales de Sub Rosa
  (`plugins/subrosa_code/shims/` : `bash zsh sh dash ksh mksh yash`, le nom
  écrit dans chaque cale), qui relancent la garde après les fichiers de
  démarrage d'un shell imbriqué ; `SHELL` est la cale du shell de la
  personne ; avant l'accord, les règles demandent pour un shell nommé par son
  chemin, `busybox`, `exec -a/-l/-c` (`BEFORE_TRUST_FLOORS`). Table des
  secrets repliée comme le disque (`path_confinement::fold_name`) ;
  `git_read` borné au dossier (`.`, `rev:./chemin`) et lu en flux
  (`jailed_git::run_capped`) ; l'inventaire des lanceurs est un test
  (`code::trust::launchers_tests`) ; note `code-prompt-v9`.
- **Passe 8 (septième audit 8,5/10, 2026-11-12, addendum du jour)** : les
  fichiers de démarrage sont lus depuis `/` (cales et `bash` du terminal,
  `plugins/subrosa_code/terminal/bash`, en tête du `PATH` du runtime non
  approuvé, que Hermes trouve par `shutil.which("bash")`) ; la garde revient
  au dossier après eux (`SUBROSA_ORIG_PWD`).
- **Passe 9 (huitième audit 9,5/10, 2026-11-12, addendum du soir)** : la
  garde ne change plus de dossier ; la cale (dans sa chaîne de commande) et
  le `bash` du terminal (juste après la ligne de la garde dans la photo de
  Hermes) vident les pièges au niveau le plus haut puis reviennent au
  dossier ; mots de contrôle de la cale protégés des alias ; les e2e
  prennent leurs dossiers sous `~/Library/Caches/subrosa-e2e/`.
- **Passe 10 (neuvième audit 9,5/10, 2026-11-13)** : après la ligne de la
  garde, la chaîne de la cale ne contient qu'un `\eval` et un mot entre
  apostrophes ; la garde réactive les commandes du shell et le mot vérifie
  qu'elles sont les siennes (sinon rien ne s'exécute) ; le `bash` du
  terminal arrête la photo si le retour n'a pas eu lieu ; prélude de Hermes
  épinglé par un test ; garde `Drop` des dossiers e2e.
- **Passe 11 (dixième audit 9,5/10, 2026-11-13)** : deux shells au lieu
  d'une vérification : le premier lit les fichiers de démarrage depuis `/`
  et ne lance que des programmes nommés par leur chemin
  (`/usr/bin/env -0 | /usr/bin/base64`), le second, sans fichier de
  démarrage, reprend l'environnement exporté, la garde, le dossier et la
  commande ; les vérifications de builtins sont retirées.
- Pas de migration : 084 reste inutilisée. Rien dans `june-api/`, aucun
  patch Hermes.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs`, `src-tauri/tests/shared_commands.rs` | `code::trust::commands::code_project_trust_status` et `code_project_trust_decide` (desktop seulement) | Réappliquer |
| `src/components/agent/CodeModeControls.tsx` | `<ProjectTrust folder sessionId>` à côté de `RunGuards` quand le mode Code est actif | Réappliquer |
| `src/lib/code-mode.ts`, `src/test/code-mode.test.tsx`, `docs/code-cli.md` | `code-prompt-v7` ; `UNTRUSTED_FALLBACK` (note à échec fermé, lue dans `prompts/untrusted.md`) ; `--trust-folder` documenté | Réappliquer |
| `src-tauri/src/hermes_bridge.rs` | Pas plus de lignes (cliquet de taille) : `agent.environment_probe: false` dans `render_hermes_config` ; `folder_trust::checked` (confiance lue une fois au démarrage), `folder_trust::shape_config` (instantané et LSP selon la confiance, passe 4), `folder_trust::prepare_app` à la place de `cmd.current_dir(&cwd)`, `folder_trust::holds` dans la réutilisation (relance quand la confiance a changé) ; tout le reste dans `code/trust/runtime.rs` | Réappliquer |
| `src-tauri/src/hermes_bridge/headless.rs`, `src-tauri/src/code/cli/{args,run}.rs`, `scripts/code-eval/` | `--trust-folder`, même préparation du runtime que l'app ; `shaped` (instantané, LSP, garde du `PATH`), la note dans `SOUL.md` (`cli_note`) et les aides de test du crible (passes 4 et 5) | Réappliquer |
| `src-tauri/src/hermes_bridge/jailed_git.rs` | `list_config` et `list_config_cached` : la config que git lit, listée par git sous les couches existantes (passe 3) | Réappliquer |
| `src-tauri/src/code/toolchain.rs` | `compose_path` ne garde que des entrées absolues (correctif de sûreté, tous modes) | Réappliquer |
| `src/locales/*.json`, `src/locales/backend-messages.json` | Textes de la carte de confiance dans les six langues | `pnpm i18n:extract` puis traduire |

## Fichiers secrets (lot C3.5, 2026-11-07, addendum d'ADR-0126)

- **Module** : `src-tauri/src/code/rules/secrets.rs` (nouveau) et ses essais
  `secrets_tests.rs`. Lire un fichier de `SECRET_FILE_PATTERNS` (sans casse,
  modèles `.env.example`/`.sample`/`.template` à part) demande : rôle « lu »
  de la lecture unique, opérande d'usage inconnu, redirection d'entrée,
  glob, lecteur récursif (dossier parcouru, 20 000 entrées au plus), code
  écrit dans l'appel (chaînes entre guillemets), `read_file`, `patch`,
  recherche de contenu. Seule une règle de l'outil `secret_file` y répond ;
  jamais un « allow » du projet, même approuvé.
- **Modèle en TEE** : le contenu ne part que vers un modèle listé avec
  `supportsTeeAttestation` (ou `e2ee`) sur le rail V1 ; sinon refus, avec les
  modèles qui conviennent. Le modèle est celui de la dernière complétion de la
  session (`post_api_request` dans `subrosa_code.py`), le catalogue lu par le
  backend du processus (`june_api::list_models`, gardé 5 min, 1,2 s au plus),
  le rail noté dans `carpe_diem::sidecar::configure_backend`.
- **Passe 2 (audit 4/10, 2026-11-07)** : la condition TEE suit ce qui peut
  sortir. Une lecture non résolue (plancher, code de l'appel, `process` vers
  un interpréteur, lecteurs implicites) vaut lecture de chaque secret du
  projet, tiré d'un index (`secret_index.rs`, reconstruit hors décision,
  sans plafond d'entrées, `rg` et git distingués). `$(<f)`, `<>`, source de
  `mv`/`cp`/`ln`, `if=`/`@`, `REV:chemin` et lecteurs git sont nommés. Liste
  propre à l'agent (`secret_names.rs`, jamais un fichier source), écrite à
  côté du greffon (`secret_names.json`) pour son échec fermé. Une session
  qui a reçu un secret le retient pour tout autre modèle (middleware
  `llm_request`). `path_confinement.rs` et `model-privacy.ts` ne sont plus
  modifiés.
- **Passe 3 (re-audit 6/10, 2026-11-09)** : sous la prison, le NOYAU tient la
  frontière : le profil Seatbelt (`push_agent_secrets`) refuse lecture,
  lien, clone, renommage et suppression des secrets de l'agent dans le home
  et le dossier de travail (dossiers du runtime exceptés, règle exacte de la
  personne rouverte). Le moteur refuse une commande qui en nomme un
  (`secret_kernel`) ; `read_file` approuvé (TEE) est servi par l'app
  (`/rules/serve`, lecteur confiné). Hors prison, le moteur seul (R1 à R4,
  R9) et la carte le dit. Rétention durable (`secret_sessions.rs`,
  `code-secret-sessions.json`) : le proxy fournisseur refuse une session
  marquée ou un contenu marqué hors TEE ; l'extraction de mémoire est sautée
  hors TEE ; l'index est invalidé par FSEvents (60 s au plus).
- **Passe 4 (audit 3 à 7/10, 2026-11-10)** : le noyau refuse aussi le
  renommage, le lien, le clone et la suppression d'un dossier dont le nom
  fait des secrets (`.ssh`, `.kube`, `.config/gh`…), l'écriture sur un
  secret (`file-write-data`), et les autres noms d'un secret faits avant le
  run (liens durs, `secret_index::aliases`) ; sa portée couvre tout ce que
  la prison peut écrire (dossier temporaire, dossiers d'état du runtime).
  Les exceptions sont dans le refus (`require-not`), plus jamais un `allow`
  après lui (il ouvrait la suppression de tout `.txt` du home). Le moteur
  lit un dossier déplacé qui contient des secrets ; un index signalé
  changé vaut inconnu tant qu'il n'est pas reconstruit. Rétention : le
  greffon nomme la session sur CHAQUE requête (plus de `/rules/marked`,
  plus de cache), ce qu'elle a reçu (`post_tool_call` : `session_search`,
  enfants délégués) ; la config nomme le home (`model.default_headers`) ;
  le proxy lit lui-même `code-secret-sessions.json` et ferme si illisible.
  La mémoire d'Hermes n'est pas écrite depuis une session marquée ;
  `search_past_chats` saute les conversations marquées. S4 (lancer une
  commande avec son `.env`) reporté en lot suivant.
- **Passe 5 (audit 4 à 7,5/10, 2026-11-10)** : le proxy refuse hors TEE
  toute requête qui porte une valeur que l'app a servie
  (`secret_values.rs` : empreintes HMAC sous une clé du trousseau, formes
  encodées, fenêtre glissante, échec fermé) ; le moteur demande avant une
  lecture du magasin des conversations du runtime (`session_store`) ;
  l'index contrôle ses fichiers d'exclusion à chaque décision ; les marques
  sont bornées (oubliées à la suppression, action « Oublier » dans
  Confidentialité, `SecretConversationsCard.tsx`, commandes
  `code_secret_marks*`) ; une note dit à la personne pourquoi un programme
  échoue en `EPERM` sur un secret. S4 reste un lot suivant.
- **Passe 6 (audit 5 à 8/10, 2026-11-10)** : un extracteur par format,
  piloté par la table (`secret_names::format_of`, `secret_formats.rs`) :
  dotenv, INI, `.npmrc`, `.netrc`, `.pgpass`, adresses, JSON, YAML, PEM ;
  seulement les champs secrets (jamais région, hôte, bucket, identifiant
  public) ; repli par entropie pour un format inconnu. Vues normalisées au
  proxy (sans blancs, minuscules, hex de `xxd`). Clé des empreintes dans un
  fichier `0600` refusé à la prison (`code-secret-values-key`), plus de
  trousseau. « Les oublier » oublie aussi les empreintes. Script de l'essai
  dans l'app : `docs/qa/c35-secret-files-app-run.md` (non lancé).
- **Piège** : Hermes refuse lui-même `read_file` de `.env`, `.env.local`,
  `.envrc`… même après l'accord (`agent/file_safety.py`) ; la lecture
  approuvée passe alors par le terminal.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/locales/*.json` | Les phrases de la carte des secrets dans les six langues | `node scripts/i18n/extract.mjs` puis traduire |
| `src-tauri/src/carpe_diem/sidecar.rs` | `configure_backend` note le rail du backend (`secrets::use_backend_base`) | Réappliquer |
| `src-tauri/src/hermes_bridge.rs`, `hermes_bridge/headless.rs`, `hermes_bridge/provider_proxy.rs` | `forward_chat_completions` reçoit la requête entière et refuse (403 `subrosa_secret_session`) une session marquée ou un contenu marqué vers un modèle hors TEE, pour l'app et la CLI ; `hermes_bridge.rs` ne grandit pas (cliquet de taille) | Réappliquer |
| `src-tauri/src/hermes_bridge/sandbox_profile.rs` | `push_agent_secrets` : section du profil qui refuse les secrets de l'agent | Réappliquer |
| `src-tauri/src/memory/extract.rs` | Extraction sautée pour une session marquée hors TEE | Réappliquer |
| `src-tauri/src/memory/past_chats.rs`, `src-tauri/src/hermes/june_context_mcp.py` | La recherche des conversations passées saute les conversations marquées (rien si les marques sont illisibles) | Réappliquer |
| `src-tauri/src/lib.rs` | Le dossier des marques est connu dès le démarrage (`secret_sessions::use_dir`) ; commandes `code_secret_marks` et `code_secret_marks_forget` | Réappliquer |
| `src/components/settings/PrivacySettingsSection.tsx` | La carte des conversations qui ont reçu un secret (`SecretConversationsCard`) | Réappliquer |
| `src-tauri/src/hermes_bridge.rs` | `sync_hermes_config` nomme le home (`provider_proxy::with_home_header`) ; `http_status_reason` déplacée dans `provider_proxy.rs` (403 Forbidden) ; la suppression d'une conversation oublie sa marque | Réappliquer |

## Le jail n'écrit plus ce qui est relu hors de lui (2026-10-25, ADR-0140)

Correctif de sécurité de 1.97.0, sorti seul. Le profil Seatbelt ferme le home
du runtime et son installation en entier, puis ne rouvre que l'état de travail
mesuré (`workspace/`, `sessions/`, `logs/`, `cache/`, `images/`,
`image_cache/`, `audio_cache/`, `state.db*`, `verification_evidence.db*`,
`auth.lock`) ; `--profile default` sur chaque commande Hermes et
`active_profile` supprimé à chaque démarrage ; `.env` réécrit par l'app depuis
son registre filtré (`hermes-settings.json`) ; les changements de Réglages
passent par un processus ponctuel de l'app hors du jail (`admin_once`) et
survivent au démarrage suivant. Un home par mode (`hermes-sandboxed/` pour le
runtime sandboxé, `hermes/` partagé et fermé au jail) ; chaque conversation a
un home propriétaire ; aucun service système ne lance un programme hors du
jail pour lui ; le runtime démarre dans sa propre session.

### Fichiers ajoutés

- `src-tauri/src/hermes_bridge/sandbox_profile.rs` (+ `sandbox_profile_tests.rs`) : le profil, sorti de `hermes_bridge.rs` (cliquet −597 lignes), la liste d'autorisation, essais noyau
- `src-tauri/src/hermes_bridge/home_split.rs` : un home par mode (`hermes-sandboxed/` pour le runtime sandboxé), routage des requêtes de tableau de bord par home (sessions fusionnées, routines et messageries sur le home partagé), lecteur ponctuel sous le jail, copie unique des conversations
- `src-tauri/src/hermes_bridge/session_owner.rs` : le home propriétaire de chaque conversation (`hermes-session-homes.json`, écrit par l'app seule), commande `hermes_record_session_home`, options de lecture durcies d'un `state.db`
- `src-tauri/src/hermes_bridge/quarantine.rs` : mise de côté unique de ce qui n'est pas à l'app, avis (ce qu'il faut refaire, éléments signalés) et « Put them back »
- `src/components/agent/HomeSplitNotice.tsx` : l'avis unique, en bandeau à l'ouverture et dans Réglages › Agent
- `src/components/agent/filesystem-root-words.ts` : libellés et descriptions du panneau Fichiers par `t()`, selon l'id du dossier
- `src-tauri/src/hermes_bridge/jail_reaper.rs` : à l'arrêt d'un runtime jailé, tue aussi ses descendants, sa session et tout processus portant sa marque `SUBROSA_JAIL_MARK`
- `src-tauri/src/confined_read.rs` (nouveau, fork) : la seule lecture, hors prison, d'un fichier que la prison peut écrire (conseil, revue de code, aperçus et téléchargements du panneau Fichiers) : `openat` composant par composant avec `O_NOFOLLOW`, fichier ordinaire seulement, taille bornée (ADR-0140, second addendum du 2026-11-03). **À unifier à la fusion** avec `src-tauri/src/code/confined.rs` de la branche `feat/code-p1-timeline`, qui fait la même chose pour ses lectures : garder une seule fonction. Écrit aussi (`write_beneath`, `remove_beneath`) pour l'annulation de la revue : même chemin sans lien, temporaire renommé dans le dossier.
- `src-tauri/src/path_confinement.rs` : `SECRET_FILE_PATTERNS`, seule liste des fichiers secrets (les anciens `SENSITIVE_FILES` et `SENSITIVE_SUFFIXES` y sont fondus ; `*.lock` reste un verrou du panneau Fichiers, pas un secret), comparée sans casse, et `secret_pathspecs()` : le conseil et la revue n'envoient jamais leur contenu ; liste unique, à réutiliser pour C3.5. Le git de l'app relit le fichier d'exclusions global de la personne (`jailed_git::person_excludes_file`, lecture texte de la config, rien d'exécuté).
- `src-tauri/src/hermes_bridge/jail_reaper_gate.rs` (nouveau, fork) : seule porte des signaux du reaper ; en test, barrière qui refuse et nomme toute cible que le test n'a pas créée (ADR-0140, addendum 2026-11-03). Entrée séparée `killpg_child` : le groupe du `Child` que l'appelant tient, rien d'autre (délai de `jailed_git`). Jamais muté (`cmp` avant et après chaque mutant).
- `src-tauri/src/hermes_bridge/jailed_git.rs` : tout `git` que l'app lance sur un dossier que le jail écrit (revue de code, conseil) : configuration neutralisée dans la portée de la commande, vérification de la configuration avant chaque commande (un `filter.*`, `diff.*.command`, `diff.*.textconv` ou `merge.*.driver` refuse le dossier), profil Seatbelt qui refuse par défaut (sur `system.sb` : git et ses aides seulement, lecture de l'installation de git, du dépôt et d'un dossier temporaire, aucun réseau), passé par `sandbox-exec -p`. Non « disclaimed » : mesuré, un git disclaimed ne lit plus un dossier sous `~/Documents`. Seconde passe (audit) : délai de 30 s par git (groupe tué), sonde et git hors du thread async (`run_async`), `--ignore-submodules=all` en ligne de commande pour `status` et `diff`, `GIT_WORK_TREE` forcé (un `core.worktree` étranger est refusé par la sonde), magasins de secrets refusés même en métadonnées. API : `run`/`run_async` remplacent `command`/`tokio_command`.
- `docs/release-notes/0140-jail.md` : notes de version proposées, français et anglais
- `src-tauri/src/hermes_bridge/mcp_oauth_origin.rs` : l'adresse de connexion OAuth MCP ne s'ouvre seule que sur une origine déclarée par le serveur (RFC 9728) Revue de sécurité : pour une connexion lancée depuis la prison, un serveur loopback ou privé ne se porte jamais garant (ni de lui-même, ni de ce que ses métadonnées déclarent) ; et le profil de la prison n'autorise `network-bind` que sur ses sockets unix et le port de son tableau de bord.
- `src-tauri/src/hermes_bridge/home_prep.rs` : squelette du home, `.env` depuis le registre, `active_profile`, fichiers possédés remplacés et non suivis
- `src-tauri/src/hermes_bridge/admin_settings.rs` : le registre, extraction par clés nommées, réinsertion dans `config.yaml`, filtre et lecteur `.env`
- `src-tauri/src/hermes_bridge/admin_once.rs` + `src-tauri/src/hermes/subrosa_admin.py` : routes de réglage exécutées hors jail, copie des skills livrées
- `src-tauri/src/hermes_bridge/jail_runtime_tests.rs` + `scripts/jail-eval/runtime_lives.py` : essais réels ignorés (runtime installé, modèle factice local, gratuits)

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/hermes_bridge.rs` | Profil et `prepare_sandbox` déplacés (`sandbox_profile::prepare`, `prepare_reader`) ; runtime lancé par `own_session` (`setsid`) au lieu de `process_group(0)` ; `hermes_bridge_cron_jobs` passe par `home_split::api_json` (home partagé) ; `mcp login` sur le home de la session, sous le jail du lecteur côté sandboxé, sans copie de jetons ; libellés du panneau Fichiers sans « Hermes » ; `dashboard_args` avec `--profile default` ; `--profile default` forcé dans `mcp login`, `skills reset`, `skills tap` et le TUI ; `sync_hermes_config` applique le registre puis `home_prep::prepare` ; `config.yaml`/`SOUL.md` via `write_owned` ; `hermes_connection_json` délègue les routes de réglage à `admin_once` ; copie des skills livrées avant un démarrage sandboxé ; `active_profile` retiré avant `gateway start` ; texte sandbox du SOUL ; anciennes constantes `HERMES_CONFIG_*` et tests du profil retirés | Réappliquer ; ne jamais rouvrir le home en racine d'écriture |
| `src-tauri/src/hermes_bridge/gateway_start.rs` | `--profile default` avant `gateway start`/`install` | Réappliquer |
| `src-tauri/src/hermes_bridge/builtin_mcp.rs` | `is_builtin_server` | Réappliquer |
| `src/lib/hermes-admin/errors.ts`, `transport.ts` | Messages sûrs par `t()`, sans nommer le runtime ; un 5xx dit « This change was not made » ; le code `setting_key_not_declared` a sa phrase | Réappliquer, garder les phrases du catalogue |
| `src-tauri/src/commands.rs`, `src-tauri/src/account/conversations.rs` | Lisent une conversation dans son home propriétaire seulement (`session_owner`), jamais « sandboxé puis partagé sur 404 » ; `state.db` ouvert en lecture seule durcie (`trusted_schema=OFF`, `cell_size_check=ON`, `query_only`) ; le backfill du compte n'attache plus la base de l'app et clé sa progression par home (`default` partagé, `sandboxed`) | Réappliquer Une tâche sans session liée n'est rapprochée par titre que dans le home de son mode (`session_owner::homes_for_unbound_task`, `hermes-task-homes.json`, champ `unrestricted` de `CreateAgentTaskRequest`), et dans le home partagé seul quand ce mode est inconnu ; tests dans `commands_hermes_tests.rs`. |
| `src-tauri/src/temporary_chat/mod.rs`, `src-tauri/src/personalization/mod.rs`, `src-tauri/src/hermes_working_dir.rs` | Nettoient ou écrivent les deux homes ; le workspace par défaut d'une session sandboxée est celui du home sandboxé | Réappliquer |
| `src-tauri/src/lib.rs` | `hermes_bridge::quarantine::{hermes_quarantine_notice, dismiss_hermes_quarantine_notice, restore_hermes_quarantine}` et `hermes_bridge::session_owner::hermes_record_session_home` dans la liste desktop (préfixe `hermes`, propre au bureau) | Réappliquer |
| `src/components/settings/AgentSettingsSection.tsx`, `src/lib/tauri.ts`, `src/app/App.tsx`, `src/styles/app.css` | Ligne « In a sandboxed session » ; l'avis unique `HomeSplitNotice` (bandeau dans `main-panel`, et Réglages › Agent) | Réappliquer |
| `src/lib/agent-session-modes.ts`, `src/components/agent/AgentWorkspace.tsx`, `src/components/chat-bar/ChatBar.tsx` | Le home d'une session est enregistré côté natif à la création et à la reprise (`recordSessionHome`, erreurs journalisées) ; libellés du panneau Fichiers par `t()` selon l'id | Réappliquer |
| `src/lib/hermes-admin/use-mcp-oauth.ts`, `src/components/settings/McpServersSection.tsx` | `authUrlUnverified` : une adresse de connexion non déclarée n'est pas ouverte, la ligne le dit avec l'hôte | Réappliquer |
| `src-tauri/Cargo.toml` | `libsqlite3-sys` direct (mode défensif) | Garder la version alignée sur sqlx-sqlite |
| `src-tauri/src/documents.rs` | `extract_beside` écrit en fichier neuf (remplace ce qui est au nom, ne le suit pas) | Réappliquer |
| `src-tauri/src/hermes_bridge/guard.rs` | Le plugin est écrit par `write_owned`, un lien à la place du dossier est retiré | Réappliquer |
| `src/lib/hermes-admin/use-skill-setup.ts`, `use-skill-detail.ts`, `use-skill-bundles.ts` | « Hermes is not running. » remplacé par une phrase traduite | Réappliquer |
| `src/test/hermes-admin-client.test.ts` | Nouvelles phrases attendues | Réappliquer |
| `src/components/settings/ConnectorsSection.tsx` (fork) | Nettoyage hérité retiré (mode figé `sandboxed`, suppression passée par le runtime jailé) : aucune copie ne survit à un démarrage | Garder la version fork |

### Pièges

- Le runtime crée `cron/`, `memories/`, `skills/`… et un `SOUL.md` par défaut au chargement de sa config : sous le jail, c'est l'app qui doit les créer avant (sans `cron/`, l'agent d'une session ne démarre pas).
- Les outils fichiers de Hermes refusent les chemins sous `/private/var` (« sensitive system path ») : un essai réel doit placer son home hors de `$TMPDIR`.
- Le home d'un essai est souvent sous `$TMPDIR`, qui est une racine d'écriture : c'est pourquoi le profil ferme le home APRÈS toutes les autorisations.
- Un basculement d'outil écrit `platform_toolsets.cli` en entier (kanban compris) : `agent.disabled_toolsets` reste le dernier mot de l'app, et `platform_toolsets.cron` n'est jamais repris du registre.
- Les journaux de l'app (`dashboard.log`, `gateway-start.log`, `settings-changes.log`, le lanceur `tui-debug-*.command`) sont dans `<données de l'app>/logs/`, plus dans `hermes/logs/` que le jail écrit ; le profil refuse les liens (symboliques et physiques) dans l'état du runtime sauf le workspace (mais pas `workspace/uploads`), et l'app n'écrit un téléversement qu'en fichier neuf.
- `.env` : liste d'autorisation tirée du schéma du runtime épinglé (`_env_schema`), pas une liste de refus ; une clé inconnue est refusée en 422 avec le code `setting_key_not_declared`.
- Un essai réel qui « plante » dans le runtime emprunté ne doit créer que des fichiers neufs : une mutation a un jour ajouté un octet à `run_agent.py` du runtime de dev (réparé, identique au bundle).
- Premier démarrage sous ADR-0140 : `quarantine.rs` met de côté (jamais ne supprime) `bin/tirith`, `hooks/`, `scripts/`, `mcp-installs/`, `plugins/` (sauf le garde), `profiles/` et les routines à `script`/`no_agent`, dans `<données de l'app>/quarantine/<date>/`, puis redémarre une fois le gateway (seulement un runtime au service nommé d'après son home).
- `gateway_auto_continue_freshness: 1`, pas 0 : pour le runtime, 0 veut dire « toujours frais » ; `gateway.delivery_ledger: false`.
- Le profil ferme par `literal` chaque ancêtre du home et du runtime jusqu'à `/` : écrire dedans reste permis, renommer ou remplacer non.
- Le gateway est TOUJOURS lancé sur le home partagé (`hermes_gateway_start_command`), même demandé depuis le runtime sandboxé ; son état « running » se lit sur le home partagé (lecteur ponctuel), pas sur le tableau de bord sandboxé qui n'a pas de gateway.
- Le profil sandboxé ferme le home partagé en entier et refuse les signaux hors du sandbox (`(deny signal (target others))` + `(allow signal (target same-sandbox))`, mesuré : le runtime arrête encore ses enfants en nouvelle session).
- Services système : LISTE D'AUTORISATION (`ALLOWED_MACH_SERVICES` : libinfo, cfprefsd agent+daemon, FSEvents, trustd.agent), mesurée en retirant chaque nom sous Python/Node/git/curl/Go/`defaults read` puis confirmée par `runtime_lives.py` ; tout le reste est refusé (LaunchServices, AppleEvents, Raccourcis, Dock, Services, window server, tccd, presse-papiers). Ne pas « réparer » un outil en ajoutant un nom sans le mesurer et l'expliquer dans l'ADR. Désavouer la responsabilité TCC (`responsibility_spawnattrs_setdisclaim`) a été mesuré et écarté : il ôte Documents/Bureau/Téléchargements au runtime.
- `write_owned` écrit un fichier neuf puis le renomme (jamais sur place) ; le premier démarrage met de côté les liens symboliques du home partagé et coupe les liens durs (copie) ; Restaurer est élément par élément et refuse les liens.
- Sockets unix : le jail ne se connecte qu'à son propre `TMPDIR` (`<temp>/subrosa-jail`), son home, son dossier de travail, `mDNSResponder` (sans lui, plus de résolution de noms) et `syslog` ; jamais aux magasins de secrets, aux écouteurs de launchd (agent ssh), à docker/colima/orbstack. `SSH_AUTH_SOCK`, `GPG_AGENT_INFO`, `DOCKER_HOST`, `TMUX` retirés de son environnement.
- Le jail n'écrit plus AUCUN temp partagé (`/private/tmp`, `/private/var/tmp`, `$TMPDIR`) : seulement `$TMPDIR/sr-jail` (son `TMPDIR`, nom court pour les sockets ≤ 104 octets). Sinon il renommait le socket d'un autre programme dans son temp et s'y connectait. Ne jamais écrire un `(allow file-write*)` vide : sans filtre, il autorise tout.
- Boucle locale : seuls les ports nommés par l'app au lancement (proxy, dashboard du runtime, serveurs MCP locaux de la personne) ; IPv6 refusé par `tcp6`/`udp6` (le filtre `ip6` fait sauter la règle localhost, mesuré). Un serveur local lancé par la session elle-même n'est plus joignable.
- `jail_reaper` reconnaît un processus du jail par le service marqueur `xyz.carpediem.subrosa.jail` AUTORISÉ et le canari `xyz.carpediem.subrosa.jail-canary` REFUSÉ (`sandbox_check`), sans condition de responsabilité (un `posix_spawn` avec désaveu ne l'évite pas) ; une question par chemin posée pour un autre processus répond toujours « refusé ».
- Le nom de `sr-jail` (et du dossier de réponse du lecteur) est fermé au jail par `(literal …)` ; `create_private_dir` crée sans suivre de lien (`O_NOFOLLOW|O_DIRECTORY`, `fchmod`).
- Les filtres réseau SBPL n'acceptent que `*` ou `localhost` : impossible de refuser une IP précise (adresse Tailscale/VPN) ; mesuré que `localhost` couvre 127.0.0.1, 0.0.0.0 et l'adresse en0.
- `src-tauri/src/council/evidence.rs` et `src-tauri/src/code_review/tree.rs` passent par `jailed_git::command` (`--no-ext-diff --no-textconv`, `cat-file blob` au lieu de `cat-file --filters`) : sans cela, un `core.fsmonitor` planté dans `.git/config` s'exécutait hors jail (présent en 1.97.0).
- Reaper : gel (`SIGSTOP`, groupe entier de tout processus trouvé dans une session autre que celle de l'app ; un processus est connu par son pid et son heure de départ, une réponse sur un processus disparu pendant la question n'est pas gardée ; un orphelin du jail inclut le processus dont le parent du jail en est un) puis `SIGKILL` de tout ce qui est gelé et des groupes gelés (un balayage fini au calme a tout arrêté, et un processus arrêté ne lance rien), borné à 5 s, marqueur propre à l'installation (hachage du chemin de l'exécutable), balayage au premier démarrage et après le lecteur. UDP sortant refusé. Dossiers de travail refusés : `~/Library/LaunchAgents`, `Application Support`, `Preferences`, `Scripts`, `Services`, `Containers`, `Group Containers`.
- `launchctl kickstart/kill/bootout/disable` passent depuis un sandbox (port d'amorçage, aucune règle SBPL mesurée ne les refuse) : le profil refuse `/bin/launchctl` ; reste documenté dans l'ADR (disponibilité, pas exécution).
- `jail_reaper` tue aussi les orphelins sous profil dont l'app est responsable (`responsibility_get_pid_responsible_for_pid` + `sandbox_check`), sauf les services XPC du système (WebKit) ; en développement lancé depuis un terminal, le responsable est le terminal.
- Le résultat du lecteur ponctuel va dans `<données de l'app>/hermes-reader-results/` (seul le profil du lecteur peut y écrire), plus dans `$TMPDIR`. `state.db` lu en mode défensif SQLite (`libsqlite3-sys` direct, même version que sqlx).
- « others » pour `signal` = un autre groupe de processus : d'où `setsid` (une session ne se rejoint pas), pas seulement `process_group(0)`.
- Le lecteur ponctuel du home sandboxé tourne sous `hermes-sandbox-reader.sb` (réécrit à chaque démarrage, sans dossier de travail ni accès CLI) et échoue fermé sans lui là où le jail s'applique.
- Jetons OAuth MCP : chaque côté se connecte dans son propre home ; aucune copie du home partagé vers celui du jail.
- La copie des conversations au partage ne bloque jamais un démarrage : un échec est journalisé, dit dans l'avis, et réessayé tant que le home sandboxé n'a pas de base à lui.
- Conflit attendu à la fusion de `feat/code-p1-checks`, qui crée aussi `sandbox_profile.rs` (refus nommés) : garder l'inversion de ce lot et y reporter la section des toolchains.

## Fusion de `main` (1.97.1, la prison) dans le plan Code (2026-11-06, ADR-0140, addendum)

La prison d'ADR-0140 gouverne désormais le runtime sandboxé de l'app ET
celui du CLI de code ; l'ancien profil du plan Code (racines d'écriture,
refus F2 par nom) n'existe plus.

- `hermes_bridge/sandbox_profile.rs` : la version de `main`, plus le refus
  des toolchains (ADR-0125) après toutes les autorisations, et les deux
  ports du service de code (`code_service_ports`) dans `prepare`.
- `hermes_bridge/headless.rs` : `cli_sandbox_profile` construit des
  `SandboxGrants` (dossier de données entier fermé, état du home rouvert,
  port du tableau de bord seul en écoute, `sr-jail`, marque, `own_session`,
  reaper à l'arrêt, refus final du dossier en mode plan) ; `config.yaml`,
  `SOUL.md` par `write_owned`, `home_prep::prepare` sur le home du CLI ;
  `write_sandbox_profile` (l'ancien chemin de l'app) supprimé ;
  `data_dir_jail_root` lit les temporaires partagés (`shared_temp_roots`).
- `hermes_bridge/guard.rs` : les deux plugins de l'app (`subrosa_guard`,
  `subrosa_code`) sont réécrits à l'identique à chaque démarrage (tout autre
  fichier retiré, `__pycache__` compris), par `write_owned`
  (`code::plugin::files()`). `quarantine.rs` : `APP_PLUGINS` épargne les deux.
- `code/toolchain.rs` : pas de préinstallation des serveurs de langage sous
  la prison (`lsp/` reste fermé, décision d'ADR-0140) ; lanceur TypeScript
  par home (`code-toolchain/<home>/typescript-lsp`) ; `run_steps` prend un
  `Jail` qui porte aussi l'environnement de la prison.
- Revue de code : `code_review/{review,tree}.rs` gardent la vue git du plan
  Code (`repo_git::View`) et l'écriture par `code::confined` ; `sensitive`
  (de `main`) s'ajoute à `not_revertible`. Conseil : `council/evidence.rs`
  garde la capture (aucun git sur le dépôt) ; `capture::shaped_like_a_secret`
  inclut `path_confinement::is_secret_file`. Les essais « plantés » de
  `jailed_git` tournent sur la revue et le conseil fusionnés.
- Front : `resolveRuntimeSession` (désormais dans
  `use-hermes-gateways.ts`) enregistre le home à la reprise ;
  `filterFilesystemEntries` passe dans `filesystem-root-words.ts` (cliquet
  d'`AgentWorkspace.tsx` à 11 708).

### Suites ouvertes par la fusion

- `confined_read.rs` et `code/confined.rs` ne sont PAS unifiés : API
  différentes (fonctions libres avec `read_resolved`/`copy_resolved` pour le
  panneau Fichiers, contre un `Root` tenu, des parcours, des écritures en
  deux temps et le `.git` de la personne gardé). Une seule fonction de
  lecture reste à faire.
- `repo_git_jail` (profil du git de la vue et du store d'ombre) : durci
  après l'audit (D3) : seuls git et ses aides s'exécutent, services système
  de la liste mesurée, signaux et préférences refusés. Reste la base
  `(allow default)` : passer au `deny default` de `jailed_git`, puis
  supprimer l'un des deux. `jailed_git` reste compilé (`allow(dead_code)`).
- Serveurs de langage en mode sandboxé et dans le CLI : les installer hors
  prison avec un `npm` de confiance, dans un dossier à côté du home.
- Deux listes de formes secrètes (`is_secret_file`,
  `shaped_like_a_secret`) : en garder une.
- Le CLI n'affiche pas l'avis de mise de côté (`quarantine`) de son home.
- Essais : depuis ADR-0140 un dossier temporaire n'est plus un dossier de
  travail (les tests du CLI prennent `~/Library/Caches`), et un `TMPDIR`
  long (`subrosa-scratch.noindex`) dépasse la limite des chemins de socket
  (104 octets) : les tests de socket et la sonde `multiprocessing` de
  `runtime_lives.py` prennent un dossier court à eux (`/private/tmp/sr-<pid>-…`).

### Audit de la fusion (2026-11-07, 6/10) : corrections D1 à D8

Détail et raisons dans l'addendum « the merge's security audit » d'ADR-0140.

- D1 : `home_prep::prepare` réécrit les dossiers de plugins du home partagé
  juste après la mise de côté, quel que soit le home qui démarre, et
  `home_prep::before_the_gateway` avant chaque `gateway start` ;
  `quarantine::APP_PLUGINS` n'épargne plus que `subrosa_guard`. Même
  correctif (pour `subrosa_guard` seul) sur `fix/jail-shared-plugins`,
  partie de `origin/main`, pour un éventuel 1.97.2 (commit seulement).
- D2 : `repo_git_jail::GIT_CANDIDATES`, `resolve_git`, `trusted_file` : git
  jamais cherché dans le `PATH` ; les binaires des Command Line Tools et de
  Xcode sont candidats après le shim `/usr/bin/git`, et une recherche ratée
  n'est pas gardée (cause du « git introuvable sous charge » du rewind :
  l'ancien repli sur le shim, qui interroge `xcodebuild` à chaque appel) ; `/opt/homebrew` rejoint les dossiers de
  travail refusés (`hermes_working_dir`).
- D3 : `repo_git_jail::render_profile` (exécution, services, signaux,
  préférences) ; `ALLOWED_MACH_SERVICES` en `pub(crate)`, module
  `sandbox_profile` en `pub(crate)`.
- D4 : `repo_git_global::read_followed` (`O_NONBLOCK`, fichier ordinaire,
  borne).
- D5 : `jail_reaper` gèle un groupe reconnu par n'importe quel membre vivant
  (`living_member`) ; essai `a_group_is_frozen_through_a_living_member_when_the_one_found_is_gone`.
  Les tests du reaper passent dans `jail_reaper_tests.rs` (le module
  dépassait le plafond de 2 000 lignes) ; la barrière n'a pas bougé.
- D6 : `code/cli/run.rs` : `hermes.mark`, `headless::reap_an_earlier_run`,
  `SIGHUP`.
- D7 : `sandbox_profile::CLI_JAIL_TMP_NAME` (`sr-jcli`).
- D8 : essai `each_home_has_its_own_launcher` ; ADR sur le `tsc` du projet.
- Conseil : `capture::ignored_by_the_person`, `Compared::withheld`,
  `without_sections` ; essai `a_globally_ignored_file_is_not_read`.

### Re-audit de la fusion (2026-11-07, 8,5/10)

- R1 : `guard::install_plugin` renvoie le nombre d'entrées étrangères ; au-delà
  de zéro sur le home partagé, `quarantine::ask_gateway_restart` (champ
  `gateway_restart` du registre) et le gateway du home partagé redémarre une
  fois au démarrage suivant (`take_gateway_restart` lit le home partagé). Même
  correctif sur `fix/jail-shared-plugins`.
- D5 : `living_member` exige `runs_under_the_jail`.
- Git : `repo_git_jail::GIT` garde l'identité du binaire et refait la recherche
  si elle change.

### Reaper et boucle `fork` sous charge (2026-11-09, ADR-0140, addendum)

Deux tests du reaper échouaient parfois dans la suite complète, jamais
seuls. Sous vraie charge, sans correctif, ils passaient 51 fois sur 51 :
la panne n'a pas été reproduite. La course a été tracée sous un
ralentissement simulé (crochet de test, 150 ms par passe), où ils
échouaient 10 fois sur 10. Correctifs dans `jail_reaper.rs` :

- chaque processus est stoppé (`SIGSTOP`) dès sa lecture dans la table
  (`read_pass`, `stop_now`) ;
- aucun numéro ne sert de preuve : le `killpg` du gel exige un témoin
  vérifié au moment du signal (sous le jail, passé par la ceinture, hors de
  la session de l'app, encore membre du groupe par `getpgid`) ; un membre
  d'un groupe gelé, un enfant d'un processus gelé (parent vérifié par sa
  date de départ) et ce que `gather` a rassemblé (par pid et date de
  départ) ne comptent que sous le jail ; la boucle finale tue chaque cible
  par pid et date de départ, sous le jail ;
- un pid listé puis disparu avant sa lecture rend la passe incertaine ;
  un zombie (que `proc_pidinfo` répond aussi `ESRCH`) ne la rend
  incertaine qu'à sa première apparition, puis est écarté, reconnu par
  pid et date de départ via `KERN_PROC_PID` (une erreur ne vaut jamais
  zombie) ; compter tout zombie comme perdu faisait durer chaque arrêt
  5,3 s, les écarter tous rouvrait une sortie calme trop tôt ; arrêt
  mesuré à nouveau au niveau d'avant ce travail (0,34 s au calme) ; une
  passe qui n'a rien gelé n'attend 15 ms que calme ou après quatre passes
  oisives de suite ;
- un autre runtime jailé encore vivant n'est jamais gelé pour un orphelin
  du jail resté dans son groupe (`live_runtime`, clés de `MARKS`) ;
- passe 5 : le profil laisse les processus du jail se signaler entre eux,
  donc un gelé relancé par un pair (`SIGCONT`) est relu et stoppé de
  nouveau (la passe n'est pas calme), et le balayage tourne par tours
  (geler, tuer, regarder de nouveau ; au plus deux tours de reprise, puis
  une passe de lecture seule) : ce qui vit encore est journalisé et rendu
  comme un échec (`Swept` est un `Result`) ; restreindre la règle de
  signal du profil (`children`, `pgrp`) casse le `pkill` d'un serveur de
  dev lancé par une commande précédente : refusé, mesuré ;
- passe 6 : un balayage en échec garde sa marque et ce qu'il a laissé
  (pid, date de départ) dans `jail-marks-to-sweep-again.json`, à côté des
  enregistrements de propriété (l'app) ou dans le dossier d'enregistrements
  de la CLI (`headless::keep_failed_marks_in`, appelé par `reap_orphans`) ;
  avant tout lancement emprisonné (`new_mark`), les marques gardées sont
  rebalayées ; la personne est avertie une fois par une bannière
  (`hermes_jail_notice`, `JailSurvivorNotice`, phrase par `t()`) ; la
  dernière passe incertaine vaut un échec ; l'e2e
  `the_guards_hold_end_to_end` affiche la sortie d'erreur de la CLI quand
  elle échoue ;
- passe 7 : chaque marque gardée enregistre le marqueur de son
  installation (le fichier est partagé entre l'app installée et les
  builds de dev) et une autre installation la laisse telle quelle ; le
  rebalayage tourne sur un fil à lui, un seul à la fois, et un lancement
  ne l'attend que 500 ms au plus ; une marque qui échoue encore attend
  60 s puis deux fois plus à chaque échec, 30 min au plus (passe 8 : plus
  aucune marque abandonnée ; le premier lancement emprisonné de chaque
  exécution les rebalaie toutes ; une marque sans marqueur, format d'avant,
  n'est oubliée que quand chacun de ses processus a disparu, lu sans
  signal ; ceux encore là sont balayés avec le marqueur courant, et elle
  ne le prend que si l'un d'eux tourne sous cette prison) ;
  un fichier illisible est journalisé, mis à part (`.corrupt-<date>`) et
  un nouveau repart ;
- passe 9 : les marques gardées vivent dans `jail_reaper_kept.rs`
  (déplacement pur, commit à part) ; une garde (`Drop`) remet le drapeau
  du rebalayage à zéro même si son fil panique (journalisé) ; chaque
  lecture-modification-écriture prend un `flock` exclusif sur un fichier
  voisin, 2 s au plus ; un verrou non obtenu n'empêche jamais le balayage
  (lecture sans verrou, seule l'écriture attend en mémoire), tenu trois
  passes de suite il est journalisé et dit à la personne ; le profil
  Seatbelt refuse lecture et écriture de `jail-marks-to-sweep-again.*`
  (mesuré : la prison ouvrait et verrouillait le fichier et son verrou) ;
  le rebalayage part aussi au démarrage de l'app (`reap_an_earlier_run`,
  fil à lui, non attendu) ; une marque sans marqueur est toujours balayée
  et n'est oubliée que si le balayage réussit et qu'aucun de ses
  processus ne vit ;
- passe 10 : un balayage n'épargne que l'orphelin portant la marque
  d'un AUTRE run vivant (prouvé sous la barrière : l'arrêt d'un run gelait
  les orphelins détachés d'un autre run vivant, serveur de dev compris) ;
  l'identité est la marque `SUBROSA_JAIL_MARK` lue par `KERN_PROCARGS2` ;
  la vie d'un run se lit dans l'état de l'app seulement (`RUNS`, terminé
  sans condition par l'arrêt, `reap_mark` et `reap_jailed_orphans`) ; tout
  autre orphelin (sans marque, illisible comme un programme Apple, marque
  inconnue ou d'un run mort) est tué : échec fermé ; une marque forgée
  d'un run vivant n'épargne que jusqu'à l'arrêt de ce run ; en test, la
  prison n'autorise que le marqueur du binaire, propre au processus, et
  chaque prise est notée avec sa raison (`taken`, `SUBROSA_REAPER_WHY`) ;
  tests `tests::runs` ;
- passe 11 : fabriquer une marque n'inscrit plus de run ; un run n'est
  inscrit que là où sa fin est sûre (runtime et runtime de la CLI :
  `remember`, vivant tant que son meneur l'est ; lecteur ponctuel et
  connexion : garde `live_run`) ; la session de terminal (B2) n'est pas
  un run ; l'identité d'un processus est le nom de service que son profil
  autorise (`sandbox-exec -D SUBROSA_JAIL_RUN=…`, `may_look_up`), jamais
  son environnement ; `process-info*` mesuré et refusé (ps, top cassent) ;
- passe 12 : un run est inscrit AVANT son lancement (`spawn_in_run`,
  garde `LiveRun` qui le termine sur tout chemin, `led_by` rattache le
  meneur), et `owns()` relit `RUNS` sous verrou à chaque décision (l'essai
  de l'audit 8, un run inscrit pendant un balayage, est devenu un test) ;
  les tests de runs en mode « noter seulement » échouent sur toute cible
  égarée (`strays`, orphelin hors prison témoin) ; l'inventaire des
  inscriptions lit toute la crate ; seul le profil de la prison autorise
  le marqueur : `jailed_git`, `repo_git_jail` et `git_env` ne sont jamais
  ceux du reaper (table dans l'ADR) ;
- passe 13 : la gestion des runs dans `jail_reaper_runs.rs` (déplacement
  pur) ; un meneur illisible à `led_by` (disparu ou zombie) termine son
  run aussitôt, en échec fermé ; `jailed_git` passe `-c gc.auto=0 -c
  maintenance.auto=false` ; le test des programmes plantés du conseil ne
  compte plus que l'appel portant le chemin propre à son dépôt ;
- passe 14 : la lecture de la date d'un meneur zombie dans `remember` est
  retirée (sans effet observable) ; les 53 attentes des tests du reaper
  attendent un événement (`until_the_event`, plafond d'une minute), une
  absence garde une fenêtre nommée (`WATCHED`) ; le test des appels
  plantés fait attendre ensemble un étranger et l'appel planté ; le
  magasin de la timeline pose `maintenance.auto=false` (testé par trace) ;
- passe 15 (tests seulement) : un meneur qui meurt après `led_by` rend son
  run mort, ses orphelins pris, une seule entrée pour sa marque
  (`a_leader_dying_after_it_is_led_ends_its_run`) ; chaque attente est
  suivie de sa vérification ; le processus épargné est surveillé pendant
  `WATCHED` ;
- passe 16 (tests seulement) : tout processus lancé par les tests du
  reaper est pris par une garde (inscrit, ou seulement surveillé :
  `LoopGuard::watching`, `watched`) avant toute ligne qui peut échouer ;
  la règle est tenue par `every_process_the_tests_start_is_watched_at_once` ;
- passe 17 (tests seulement) : un seul point de lancement dans les tests
  du reaper, `spawn_watched` (et `spawn_watched_in_run`), qui rend le
  processus avec sa garde liée à son pid et à sa date ; l'inventaire
  `every_launch_of_the_tests_is_spawn_watched` n'a plus aucune exemption ;
  la garde n'achève un pid que s'il a la date confiée, et une session que
  si son numéro mène encore la session confiée (testés) ;
- passe 18 (tests et configuration de clippy) : l'interdiction des
  lancements est confiée à clippy. `src-tauri/clippy.toml` déclare
  `disallowed-methods` (spawn, status et output de `Command`, std et tokio,
  `CommandExt::exec`, `fork`, `posix_spawn(p)`, la famille `exec`,
  `system`, `popen` de libc). `Cargo.toml` laisse la règle éteinte pour la
  crate, qui lance des processus par conception. Les trois fichiers de
  tests du reaper la refusent (`#![deny]`), et seul `watched_child` l'y
  permet. Par défaut, un lancement a sa propre session, surveillée
  (`spawn_watched_in_harness_session` ne sert qu'à `a_jailed_sleeper(true)`).
  L'orphelin d'une double fourche attend un octet du test (`go_pipe`) avant
  d'agir, et finit seul si le test échoue avant. À la reprise d'amont,
  garder les deux blocs de `Cargo.toml` et de `clippy.toml` ;
- un membre disparu pendant la question : le groupe répond par un membre
  vivant du jail (`living_member`, arrêt quand la liste du groupe ne change
  plus, `CHASE`, `CHASES_PER_GROUP`), puis le gel retrouve son témoin par
  la même poursuite bornée (remettre ce membre au gel a été essayé, son
  mutant a survécu : retiré) ;
- le regel du premier passage est retiré (inutile une fois chaque membre
  stoppé à la lecture, mesuré) ; les crochets de test sont une seule
  interface (`hooks`).

Tests : `a_recycled_group_number_is_never_signalled`,
`a_chase_ends_on_a_group_that_does_not_change`,
`a_group_answers_for_a_member_gone_while_asked`,
`a_loop_that_changes_group_at_each_fork_dies_*`,
`a_loop_resumed_after_its_group_froze_dies_all_the_same` (le `SIGCONT`
passe par la barrière), `a_link_by_number_alone_takes_nothing`,
`a_process_gone_before_it_is_read_leaves_the_pass_unsure`,
`a_group_is_frozen_only_through_a_witness_that_passes_every_check`,
`a_live_runtime_is_not_frozen_for_an_orphan_left_in_its_group` (qui
vérifie aussi la mort de l'orphelin), `a_zombie_leaves_one_pass_unsure`,
`a_pass_waits_only_when_it_is_quiet_or_idle_for_long`,
`a_frozen_process_found_running_is_stopped_again`,
`what_a_kill_leaves_running_dies_in_the_next_round`,
`a_round_that_froze_nothing_ends_the_sweep_only_when_quiet`, la paire qui
se relance (calme et ralentie), le tour coupé, la boucle `setsid` cadencée
par le harnais (qui seul inscrit chaque pid et chaque session), l'échec
rendu par la borne, les décalages de l'entrée noyau. Les
tests de boucle échouent si la barrière a refusé une cible hors de la
boucle (crochet `before_the_group_signal`). Limite écrite : une boucle
`setsid` à chaque fork n'est pas mesurable sous la barrière. Même
correctif sur `fix/jail-reaper-load` (déplacement des tests, passes 2 à
5). Mutants sur le code commité : 16, puis 9 pour la passe 4, puis
7 pour la passe 5, tous attrapés (deux campagnes avaient d'abord
laissé survivre le regel, les tours et la règle du tour vide : chacun a
reçu un test déterministe) (une première campagne avait fait retirer la remise au gel).
Les tests des gardes (liens, témoin, zombie, pause, B3) vivent dans
`jail_reaper_guard_tests.rs` (`tests::guards`), sous le plafond de taille.
Bancs, mesures et journaux : `_pilot/reaper/`.

## La surface faite pour relire (2026-11-14, palier P2 du plan Code, lots C2.1 à C2.3)

Le palier que la personne voit. Tout est additif, sous `src/components/code/`
et `src/lib/code/` ; `AgentWorkspace.tsx` ne grossit pas. Le banc navigateur
est `code-lab.html` (pas une entrée de build, comme `note-lab.html`) :
`src/dev/code-lab.tsx` monte chaque surface derrière un faux pont Tauri
(`src/dev/code-lab-bridge.ts`) qui note chaque commande envoyée, et
`pnpm test:e2e` (`playwright.config.ts`, `e2e/code/`) y joue les parcours.

**C2.1, les lignes d'outil.** Un appel de run se lit comme des événements de
code (ADR-0123) : `src/lib/code/tool-events.ts` porte la moitié « outils » de
l'adaptateur Hermes de Rust (`tool.start`, `tool.progress`, `tool.complete`,
`agent.terminal.output`) et `src/test/code-tool-events.test.ts` exige la sortie
dorée de Rust sur la course enregistrée (point 4 de l'ADR-0123).
`src/lib/code/tool-rows.ts` plie un appel en une ligne, depuis ce que le chat
garde de lui (nom d'outil, arguments, résultat, en direct ou relu), et
`src/components/code/tool-rows/` la dessine : lecture (fichier, lignes,
ouverture), recherche (nombre, résultats qui ouvrent le fichier à la ligne),
modification (diff compact, stratégie, « modification approximative » quand
elle n'est pas `exact`, formateur, diagnostics), commande (code de sortie,
sortie dans un xterm en lecture seule, chargé à la demande). Le corps d'une
ligne n'est construit qu'à son ouverture : un run en a des dizaines.

Dépendances (versions exactes, licences lues) : `@xterm/xterm` 6.0.0 (MIT),
`@playwright/test` 1.64.1 (Apache-2.0, dev ; même révision de Chromium que
le cache local, 1248). Taille du bundle mesurée avant et après dans
`_pilot/p2/`.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/lib/agent-chat-runtime.ts` | `AgentChatToolPart.raw` (nom d'outil, arguments, résultat, charges des trames) rempli sur les trois chemins (appel stocké, ligne `tool`, trame vivante) et fusionné par `upsertToolPart` ; `liveToolRaw`, `mergeToolRaw` | Réappliquer |
| `src/components/agent/AgentToolRow.tsx` | Une ligne lisible en événements de code (lecture, recherche, modification, commande) montre ses faits sur la ligne et son corps à l'ouverture ; glyphe pris du genre d'appel | Réappliquer |
| `package.json`, `pnpm-lock.yaml` | `@xterm/xterm`, `@playwright/test`, script `test:e2e` | Réappliquer |
| `biome.json` | `e2e/**` inclus | Réappliquer |
| `.gitignore` | `.playwright-results/`, `playwright-report/` | Réappliquer |
| `src/test/agent-workspace.test.tsx` | « keeps saying a background task is running » cherche la commande dans l'avis du composer : la ligne d'outil la nomme aussi | Réappliquer |

**C2.2, la revue par hunk.** Au-dessus de `code_review` (ADR-0090), sans
toucher aux mots « garder » et « annuler ». Rust : `code_review_hunk`
(`src-tauri/src/code_review/hunks.rs`, desktop seul, couvert par le préfixe
`code_review::` de `src-tauri/tests/shared_commands.rs`) recalcule le diff du
départ au dossier, ne prend le hunk que si celui à cette position a encore le
texte lu (sinon `code_review_hunk_moved`), puis, pour **garder**, écrit dans le
départ le fichier avec ce seul hunk appliqué (`diffy::apply` d'un patch d'un
hunk, blob gardé dans le magasin, `set_base_entry`), pour **annuler**, remet
sur le disque le fichier sans ce hunk par la même restauration que le fichier
entier (`Store::restore`). Fichier secret ou binaire refusé ; une revue v1 (sur
copies) reste fichier par fichier. TypeScript : `src/lib/code/hunks.ts`
(découpe, « forme seule » = mêmes jetons des deux côtés, risque = jetons de
code changés au-delà de la plus longue sous-suite commune, commentaires à part),
`src/components/code/review/` (vue `@codemirror/merge` chargée à la demande,
clavier J K A R C, « Masquer les changements de forme », commentaires),
« Demander une correction » envoie les commentaires comme prochain message par
les coutures du chat (`src/lib/code/chat-seams.ts`, remises par
`turnRewrites.seams`). Dépendances : `@codemirror/merge` 6.12.3,
`@codemirror/view` 6.43.15, `@codemirror/state` 6.7.6 (MIT).

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/components/agent/AgentWorkspace.tsx` | `turnRewriteDeps` passe par `turnRewrites.seams({…})` (même nombre de lignes) | Réappliquer |
| `src/lib/hermes-turn-rewrite-actions.ts` | `seams` (remet les coutures aux surfaces de code) | Réappliquer |
| `src/components/agent/CodeReviewPanel.tsx` | Un fichier texte se relit par hunk (`FileHunks`), barre « Masquer les changements de forme » et touches, « Demander une correction », pastille « Forme seule » | Réappliquer |
| `src-tauri/src/code_review/{mod,review,timeline_review,timeline_tests}.rs` | `code_review_hunk`, `is_text` et `changed_now` visibles du module, `set_base_entry` sorti de `keep`, tests sur un vrai magasin | Réappliquer |
| `src-tauri/src/lib.rs` | `code_review::code_review_hunk` dans la liste desktop | Réappliquer |

**C2.3, le rail et le retour.** Rien de neuf côté Rust : le rail lit
`code_timeline_list` et revient par `code_timeline_restore` (ADR-0124).
`src/lib/code/timeline.ts` replie les étapes : les étapes vides de suite (les
étapes partielles, bruit connu de la timeline, avec `repeats`) font une ligne
« N appels n'ont rien changé de visible » ; une étape est **annulée** quand
elle n'est pas sur la chaîne qui mène à la dernière étape (après un retour à
`m`, le dossier est celui d'après `m`), elle reste repliée et barrée, et la
rétablir est un retour à la dernière étape de sa série. Le retour de la
**conversation** passe par le `/undo` du runtime (`rewindConversation`, à côté
de « Branch here » et « Edit ») : on garde l'échange de l'appel de l'étape
(`src/lib/code/conversation-rewind.ts`), le premier message retiré revient dans
le composer. `src/components/code/timeline/StepRail.tsx`, ouvert par le bouton
« Étapes » du Code mode (`CodeModeControls`), dans un `Dialog`.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/lib/hermes-turn-rewrite-actions.ts` | `rewindConversation` (le `/undo` en place, le message retiré remis au composer) | Réappliquer |
| `src/components/agent/CodeModeControls.tsx` | Bouton « Étapes » et le rail dans un `Dialog` | Réappliquer |
| `playwright.config.ts`, `.gitignore` | Sorties de Playwright dans `.playwright-results/`, hors de `e2e/` que Biome lit | Réappliquer |

**C2.4, votre terminal.** `src-tauri/src/code/surface/terminal.rs` lance le
shell de connexion de la personne dans un pseudo-terminal (`portable-pty`
=0.9.0, MIT ; ConPTY sous Windows, non essayé sur une machine Windows), dans
le dossier du run revalidé, hors prison, sans les variables de l'app
(`JUNE_`, `OS_JUNE_`, `SUBROSA_`, `CARPE_DIEM`, `HERMES_`, `TAURI_`). Sortie
en base64 sur `subrosa://code-terminal` ; huit terminaux au plus. Commandes
desktop `code_terminal_{open,write,resize,close}` (préfixe `code::surface::`
dans `shared_commands.rs`). Côté fenêtre : le **panneau du mode Code**
(`src/components/code/dock/`), en bas de la fenêtre, non modal, avec le rail
des étapes (sorti du dialogue de C2.3, donc « en bas » comme dans le plan) et
le terminal ; un onglet vu reste monté, le shell survit à la fermeture du
panneau. L'interface dit que ce terminal n'est pas celui de l'assistant. Les
deux terminaux (celui-ci et celui des lignes d'outil de C2.1) suivent le
thème clair ou sombre (`src/lib/code/terminal.ts`, `watchTheme`).

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/Cargo.toml`, `Cargo.lock` | `portable-pty = "=0.9.0"` (desktop) | Réappliquer |
| `src-tauri/src/lib.rs` | `code::surface::terminal::*` dans la liste desktop | Réappliquer |
| `src-tauri/tests/shared_commands.rs` | Préfixe desktop `code::surface::` | Réappliquer |

**C2.5, Plan, Build, Auto et le budget.** Le mode est sur la ligne du run
(`code_runs.mode`, `runs::set_mode`) et en mémoire pour le service de code
(`code::surface::modes`) ; la route `/rules/decide` répond avant les règles
quand le run est en Plan : lecture (`read_file`, `search_files`) laissée aux
règles, écriture seulement sur `.subrosa/plan.md` du dossier, toute commande
ou code refusé avec la raison. Build = les règles de C3.1. Auto refusé
(`code_mode_auto_unavailable`) et grisé avec sa raison visible. L'assistant
est prévenu par une note ajoutée au bloc Code mode (`PLAN_MODE_NOTE`). Le
plan s'affiche dans le panneau, « Approuver et passer en Build » change de
mode et envoie le message d'approbation par les coutures du chat. La barre
du run (mode puis budget) est dans la barre de session. **`.git` en lecture
seule sous prison** (F11 de l'audit des règles, addendum ADR-0126) : le
profil Seatbelt refuse toute écriture sous un `.git` du dossier de travail,
prouvé par `sandbox_profile_git_tests.rs` sous la vraie prison. Limite : les
outils hors de `RULES_TOOLS` du greffon (`delegate_task`, les MCP comme
`structural_rewrite_apply`) ne passent pas par la question des règles, donc
pas par le mode Plan.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/hermes_bridge/sandbox_profile.rs` | Refus d'écriture sous tout `.git` du dossier de travail, après toutes les permissions ; module de tests `git_tests` | Réappliquer |
| `src-tauri/src/code/service/mod.rs` | `/rules/decide` : le mode Plan répond avant les règles | Réappliquer |
| `src-tauri/src/code/runs.rs` | `set_mode` | Réappliquer |
| `src-tauri/src/lib.rs` | `code::surface::modes::*` dans la liste desktop | Réappliquer |
| `src/lib/code-mode.ts` | Note du mode Plan ajoutée au bloc Code mode | Réappliquer |

**C2.6, fichiers, visionneuse et éditeur.** Un arbre léger tiré de
`hermes_bridge_filesystem_snapshot` (`.git` caché), une visionneuse
CodeMirror 6 (`@codemirror/commands` =6.11.1, MIT, pour l'historique et ⌘S)
où une petite modification s'enregistre par `code_file_save` (fichier
existant, confiné, ni secret ni sous `.git`, et seulement s'il contient encore
ce qui a été montré ; l'historique le compte « à la main »), et « Ouvrir dans
votre éditeur » à la ligne du curseur : VS Code, Cursor, Zed et Xcode,
détectés sur le `PATH` puis à leur place habituelle (`code_editors`,
`code_open_in_editor`). Dans les tests, le lancement passe par un
enregistreur : aucune application ne s'ouvre sur le bureau.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | `code::surface::files::*` dans la liste desktop | Réappliquer |
| `package.json`, `pnpm-lock.yaml` | `@codemirror/commands` 6.11.1 | Réappliquer |

**C2.7, les raccourcis.** La carte de la section 6 (`src/lib/code/shortcuts.ts`)
est offerte à la palette ⌘K comme commandes de l'écran
(`contextual-commands`), chaque raccourci avec son équivalent visible :
J K A R C (la revue), ⇧Tab (Plan ou Build, seulement quand rien n'a le
focus, pour ne pas voler le retour du focus), ⌘↵ (la carte d'approbation en
attente, « Approuver une fois »), Échap (déjà « Arrêter »), ⌃` (votre
terminal), ⌘Z (le rail ouvert sur l'étape d'avant la dernière, hors champ
de saisie : le reste de C2.3) et ⌘O (votre éditeur). Le banc a une surface
`session` (barre de session, panneau, palette) et quatre parcours de plus :
quatorze en tout. La surface à trois volets du plan n'est pas construite :
elle demande de recomposer la mise en page d'`AgentWorkspace.tsx`, ce que le
cliquet de taille interdit ici ; le panneau du bas en tient lieu (rail en
bas, terminal, fichiers, plan), sans la colonne des runs à gauche.

**Correctifs de sécurité de C2.4 à C2.6 (2026-11-14, addendum ADR-0126).**
Votre terminal ne s'ouvre que pour un projet approuvé (`may_open_terminal`,
qui refuse sur cette branche jusqu'à la fusion de C3.2), force
`core.fsmonitor=false` par `GIT_CONFIG_*`, envoie sa sortie par un
`tauri::ipc::Channel` à la seule fenêtre qui l'a ouvert, et n'obéit qu'à
elle (seule la fenêtre `main` en ouvre un). Le mode Plan échoue fermé : mode
inconnu ou illisible = Plan, mode relu de la ligne du run à la création et au
suivi, liste fermée d'outils (le greffon demande désormais au service pour
tout outil, `mode_only`, écritures sans chemin lisible comprises, et garde
le dernier mode entendu dans `_subrosa_code_state`), seul un `allow`
explicite passe en Plan, et le silence du service bloque sauf pour une
session entendue en Build ; le service répond Plan avant le contrôle du
runtime, plan reconnu par son chemin réel sans lien. La visionneuse refuse tout chemin qui passe par un
lien et écrit sans suivre de lien. Le mode Plan du CLI (`--mode plan`) refuse
désormais aussi les commandes, plus strict qu'avant.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/hermes/subrosa_code.py` | `rules_question` envoie `patch_mode` et pose `mode_only` pour tout outil sans règle ; `_mode_gate`, `_LAST_MODE`, blocage si le dernier mode entendu est Plan | Réappliquer |
| `src-tauri/src/code/rules/mod.rs` | `Ask.patch_mode`, `Ask.mode_only` | Réappliquer |
| `src-tauri/src/code/service/mod.rs` | La réponse porte `mode` ; une question `mode_only` hors Plan est permise ; `register` (tests seulement) range en Build un run sans ligne | Réappliquer |
| `src-tauri/src/code/commands.rs` | `ensure_live` apprend au service le mode lu sur la ligne | Réappliquer |

**Seconde passe de P2 (2026-11-14, audit P2, addendum ADR-0126).** Un dépôt
git nu planté sous la prison ne s'exécute plus chez la personne : votre
terminal part d'une liste fermée de variables et force
`safe.bareRepository=explicit` et `core.fsmonitor=false` ; tous les git de
l'app portent les deux clés (et `GIT_CEILING_DIRECTORIES` pour le git emprisonné) ;
la prison refuse tout fichier nommé `HEAD` dans le projet seulement (le
cache garde `git clone` et les dépendances git), refus écrit après la
dernière autorisation d'écriture du profil (comme celui de `.git`,
`push_last_denies`) ; un dépôt nu préparé ailleurs puis déplacé est tenu par
les clés forcées. Quand le service se tait, seule une session
qu'il a dite sans exécution (`tracked: false`, gardé dans `_followed` de
`_subrosa_code_state`) passe : une exécution suivie, une session pas encore
répondue et une lignée illisible sont bloquées (« Sub Rosa's code service is
not answering »). Plan est utilisable :
liste fermée d'outils sans effet (`PLAN_READ_ONLY_TOOLS`), une nouvelle
conversation peut démarrer en Plan (« Plan d'abord », `mode` de
`code_review_start`), le plan est approuvé par son empreinte
(`code_plan_read` / `code_plan_approve`, refus `code_plan_changed`) et son
texte est envoyé à l'assistant. « Forme seule » dépend du langage du fichier
(`layoutOf` dans `src/lib/code/hunks.ts`) : l'indentation et les sauts de
ligne ne sont de la forme que pour une liste fermée (Rust, C/C++, Java, C#,
Kotlin, CSS, JSON), jamais en Python, YAML, Makefile, JS/TS ni Go, et rien
n'est de la forme dans un langage inconnu. La revue est dans le panneau
latéral droit (`ReviewSidePanel`, sans ligne de plus dans
`AgentWorkspace.tsx`) ; le dock remonte le composeur
(`body[data-code-dock]`) et suit `--sidebar-w-current` ; le rail montre tout
le rapport de retour, avec « Remettre cette version » et « Mettre de côté
les journaux illisibles » ; une action sur un hunk à la fois. Poids réel de
P2 au démarrage (mesure rejouée contre `7c5dc04aa`, gzip) : +21,3 Kio dans
`i18n.js` (les six catalogues, chargés au démarrage, ADR-0047), et +44,2 Kio
en comptant le chunk App (App.js +19,9, App.css +2,2) ; xterm et CodeMirror
restent à la demande. Les catalogues du Code mode ne sont pas sortis du
démarrage : il faudrait un second catalogue par langue et une porte i18n qui
le vérifie.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/code/surface/terminal.rs` | Environnement en liste fermée, clés git forcées, `open_terminal` testable | Réappliquer |
| `src-tauri/src/hermes_bridge/{jailed_git,sandbox_profile}.rs`, `src-tauri/src/code/{repo_git,git_env}.rs` | `safe.bareRepository`, plafond de recherche, refus de `HEAD` sous la prison | Réappliquer |
| `src-tauri/src/hermes/subrosa_code.py` | `_followed`, `_is_followed`, silence bloquant pour les seules sessions suivies | Réappliquer |
| `src-tauri/src/code/surface/modes.rs`, `src-tauri/src/code_review/mod.rs`, `src-tauri/src/code/commands.rs` | Outils de Plan en lecture, plan approuvé par empreinte, run créé en Plan | Réappliquer |
| `src/components/code/review/ReviewSidePanel.tsx`, `src/styles/code-review.css`, `code-dock.css` | Revue en panneau latéral, composeur au-dessus du dock | Réappliquer |

**Troisième passe de P2 (2026-11-14, contre-vérification de l'audit).** Un
dépôt git complet préparé dans le cache puis déplacé d'un bloc dans le projet
est reconnu par son contenu (`src-tauri/src/code/surface/repos.rs` : `.git` à
toute casse, dossier ou fichier, et disposition nue `HEAD` + `objects/` +
`refs/` sous n'importe quel nom), comparé à la liste prise au départ du run
(gardée dans `code-repositories/` des données de l'app). Un dépôt apparu est
en tête de la revue au risque le plus élevé (`AppearedRepositories.tsx`),
« Garder » demande un second clic et la commande
`code_review_keep_repository` refuse sans `confirmed` ; `may_open_terminal`
reste fermé tant qu'il n'est pas revu. « Forme seule » devient une règle
fermée : jamais un espace au milieu d'une ligne, jamais une ligne jointe ou
coupée ; indentation, espaces de fin et lignes vides seulement pour Rust,
C/C++, Java, C#, CSS et JSON (Kotlin et Swift retirés). Le « pas de run »
qu'une session a reçu ne vaut que pour son tour (`_turn_ended`). Passe 4 :
l'identité d'un dépôt est l'empreinte de tout son dossier git sauf une liste
fermée de données (`objects/` hors `objects/info/`, `index`, `logs/`,
`refs/`, `packed-refs`, les `*_HEAD` de passage, `COMMIT_EDITMSG`,
`description`, et le contenu de `HEAD`, dont l'entrée reste), par dossier git (`modules/*`, `worktrees/*` compris), bornée
en entrées, octets et temps.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/code/surface/repos.rs` | Dépôts apparus, par contenu, base au départ du run | Réappliquer |
| `src-tauri/src/code/surface/terminal.rs` | `may_open_terminal` refuse tant qu'un dépôt apparu n'est pas revu | Réappliquer |
| `src-tauri/src/code_review/mod.rs`, `src/components/code/review/AppearedRepositories.tsx` | Revue : dépôts apparus, garde confirmée | Réappliquer |
| `src/lib/code/hunks.ts` | Règle de forme fermée | Réappliquer |
| `src-tauri/src/hermes/subrosa_code.py` | « Pas de run » valable un tour | Réappliquer |

## Le passe-plat `/v1/messages` (lot C4.2, 2026-11-14, ADR-0128)

Une route fork-side sur le loopback pour un moteur externe (Claude Code,
C4.3, qui pointe `ANTHROPIC_BASE_URL` dessus), relayée vers Carpe Diem avec
la clé `cdm_` du trousseau, appelée en direct (schéma d'ADR-0008), jamais
par le sidecar. Rien dans `june-api/`, aucun patch Hermes géré, aucune
migration, aucune commande Tauri (l'API est côté Rust : `open_run`,
`close_run`, `set_budget`, `cache_stats` ; le réglage du budget dans la
barre est C2.5).

- **Fichiers ajoutés** : `src-tauri/src/code/anthropic_passthrough.rs`
  (registre des runs par jeton, liste fermée, budget et solde, relais),
  `anthropic_passthrough/meter.rs` (lecture de l'usage au passage, prix,
  plafond d'une requête, pur), `anthropic_passthrough/tests.rs` (faux
  Carpe Diem qui rejoue le flux réel du 2026-11-14, coupé, sans usage, en
  erreur), ADR-0128.
- **Portes, toutes en échec fermé** : jeton de run (Bearer ou `x-api-key`,
  temps constant, avant le corps ; `Origin` refusé) ; modèles = texte du
  catalogue Carpe Diem avec prix d'entrée et de sortie publiés, id exact
  (liste illisible ou vide : tout est refusé) ; budget (compté + estimations
  en vol) avant l'appel et à chaque chunk, coupure par une trame d'erreur
  Anthropic ; solde (lecture rail-aware de l'app, une minute au plus,
  rafraîchie par `x-carpe-available-credits`) au-dessus de la réserve du
  run, illisible = refus ; un flux coupé, une trame d'erreur ou un usage
  absent comptent le plafond de la requête (octets × prix d'entrée le plus
  cher + 8 192 jetons de l'opérateur + `max_tokens` × prix de sortie).
- **Journal d'egress** : une ligne par appel, finalité `code run <id>`. La
  table n'a pas de colonne de jetons (migration 021) : les jetons sont dans
  `PassStats` du run et dans la ligne de journal de l'appel.
- **Mesuré au réel (un appel, 2026-11-14)** : `claude-haiku-5-5`, 1 767
  jetons d'entrée (le prompt système de l'opérateur pour « Say hi. ») et 6
  de sortie, environ 0,00008 $ ; `message_start` à zéro, tout l'usage dans
  `message_delta`, `x-carpe-route: tee`, pas d'en-tête de reçu.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src/locales/{en,fr,de,it,es,pt-BR}.json`, `backend-messages.json` | 13 phrases `tr!` du passe-plat (`pnpm i18n:extract`, traduites) | Réappliquer (relancer l'extraction) |

`src-tauri/src/code/mod.rs`, `CONTEXT.md` (terme « Passthrough »),
`docs/index.md` et `docs/parity/code.md` sont des fichiers du fork.

### Pièges

- **Ne pas passer par le port des plugins** : un flux de plusieurs minutes
  y tiendrait une place ; le passe-plat a son port, son thread et 16
  places.
- **Encodage chunked vers le moteur** : sans lui, une coupure en amont
  ressemblerait à une réponse courte et complète.
- **`?beta=true`** : Claude Code l'ajoute ; c'est la seule requête relayée.
- **Porte 1 % (P4)** : procédure dans ADR-0128 (`/buyer/usage` sur
  `[t0, t1]`, même nombre d'appels, écart ≤ 1 %, aucun appel compté au
  plafond) ; la mesure réelle vient avec C4.3, au banc.
- **Le journal se teste par ce qui y est écrit, pas par un abonné** : un
  abonné `tracing` posé par `set_default` rate des lignes quand d'autres
  tests du processus touchent les mêmes sites d'appel en parallèle (vu en
  campagne : test vert seul, rouge en lot). Chaque ligne est donc construite
  entière (`Service::log`) et, en test, gardée par le service.
- **Campagne de mutation (2026-11-14, copie hors dépôt, mutants commutables
  par variable d'environnement, une seule compilation)** : 19 mutants sur
  les portes (comptage : fin de flux, trame d'erreur, usage sans sortie,
  entrée nulle, max début/delta, provision de l'opérateur, plafond compté
  à zéro ; plafond : budget avant l'appel et pendant le flux ; solde : seuil
  et lecture illisible ; liste : type texte, id exact, ouverture du run ;
  jeton : comparaison, `Origin`, préfixe `Bearer` ; clé : masquage, préfixe
  `cdm_`), 19 tués.
- **Réservation du plafond (2026-11-14, addendum d'ADR-0128, après une
  revue de sécurité)** : le premier commit réservait 0 à l'entrée, donc N
  appels concurrents passaient ensemble. Désormais chaque requête réserve
  son plafond sous le verrou du run et contre le solde avant le relais ;
  la réservation ne descend jamais tant que la réponse peut grandir ;
  `max_tokens` n'est jamais abaissé (refus si le plafond ne tient pas,
  JSON compris) ; une ligne SSE trop longue compte ses octets. 6 mutants,
  6 tués.

### Passe 2 après l'audit indépendant (2026-11-14, second addendum d'ADR-0128)

L'audit de `b75e837b2` donnait 6,4/10. Ses 23 essais sont des tests de
non-régression (`anthropic_passthrough/audit_tests.rs`, chaque défaut
affirmé corrigé), à côté de `pass2_tests.rs`. Ce qui change :

- **Coût de l'opérateur** : `x-carpe-cost-usdc-micro` compte quand il est
  plus haut que l'usage tarifé. Mesuré (un appel non streamé, environ
  0,00002 $) : Carpe Diem ne l'envoie pas sur `/v1/messages` ;
  `PassStats.cost_unreported` le compte ; illisible = plafond. Le même appel
  a rendu 16 jetons de sortie pour `max_tokens` 5 : le plafond ajoute 1 024.
- **Corps en liste fermée** (`anthropic_passthrough/body.rs`) : champs hors
  liste et outils exécutés par l'opérateur RETIRÉS (journalisés par nom),
  document ou image par adresse ou fichier REFUSÉ, `anthropic-beta` à cinq
  drapeaux nommés. Le corps est réécrit (clés triées).
- **Prix** : catalogue relu à chaque ouverture de run, jamais après minuit
  UTC ni 15 min ni pour une autre adresse ; le run compte au plus cher vu ;
  doublon = le plus cher ; `max_completion_tokens` et `context_length`
  requis.
- **Erreurs fixes** : aucun mot de l'opérateur ne repart ; 451 et 410 →
  403 non relancé ; le corps reçu ne laisse au journal que son `code`.
- **Bornes** : `max_tokens` > sortie du modèle refusé ; usage impossible =
  plafond, estimation bornée au modèle ; la phrase de solde cite le solde
  rapporté par l'opérateur.
- **Connexions** : salle d'attente de 64 places (2 s pour l'en-tête), place
  prise après le jeton, délai d'écriture de 30 s, `Host` vérifié.
- **Reste** : `close_run` coupe et compte les réponses en cours (C4.3
  l'appelle à la fin de session du moteur) ; un run id ne s'ouvre pas deux
  fois ; jeton `Redacted` ; une réponse finie sur le chunk qui dépasse est
  rendue entière ; le trousseau est lu une fois par run, hors du thread.
- **Campagne de la passe 2** : 26 mutants (dont les six survivants de
  l'auditeur), 26 tués. Piège : un mutant « place prise avant le jeton »
  posé après la lecture de l'en-tête ne change rien ; il doit précéder
  `read_head`.
- **Revue de la passe 2 (2026-11-14, troisième addendum d'ADR-0128)** :
  salle d'attente pleine = la plus ANCIENNE connexion muette évincée, jamais
  la nouvelle ni une qui a envoyé son en-tête (`Room`, `Seat`) ; images
  comptées à `max(1 600, l × h / 750)` jetons (dimensions lues dans
  l'en-tête PNG, JPEG, GIF, WebP), PDF à 4 600 jetons par page (pages lues,
  illisible = refus), chaque bloc au plus grand de ce compte et de ses
  octets. Tests dans `review_tests.rs`.
- **Passe 3 (2026-11-15, quatrième addendum d'ADR-0128)** : un refus parce
  que le plafond ne tient pas a sa phrase avec les montants et son compteur
  (`ceiling_refused`) ; le corps est fermé à tous les niveaux (clés par
  objet, types de blocs en liste fermée, un type inconnu refuse) ; la
  fraîcheur du catalogue est testée à l'appel (horloge de test
  `days_ahead`). C4.3 doit fixer `CLAUDE_CODE_MAX_OUTPUT_TOKENS` et
  dimensionner le budget d'un run moteur (plafond Claude Code ≈ 2,40 $ pour
  ≈ 0,07 $ réels). Essais de la contre-vérification dans `audit2_tests.rs`.
- **PDF refusés (2026-11-15, quatrième addendum d'ADR-0128, point 5)** :
  le compteur de pages maison était trompé par `/ObjStm` et les noms
  échappés, et le texte d'une page n'a pas de borne. Tout `document` PDF
  (déclaré ou commençant par `%PDF`, encodé ou non) est refusé ; les
  documents en texte passent, comptés à leurs octets. `pdf_pages` et
  `PDF_PAGE_TOKENS` supprimés.
- **Campagne de la passe 3** : 6 mutants (phrase du refus, compteur, clé
  imbriquée gardée, type de bloc inconnu admis, catalogue jamais relu à
  l'appel, refus des PDF retiré), 6 tués. Suites lourdes sous
  `_pilot/one-suite.py`, la lib avec `--test-threads=2` (règle du
  2026-11-15).
  La salle d'attente vit dans `anthropic_passthrough/room.rs` (le fichier
  principal restait sous le plafond de 2 000 lignes du cliquet).

## Fusion de P2 et P3 (2026-11-15, addendum d'ADR-0126)

- **Terminal** : `code/surface/terminal.rs::may_open_terminal(folder, trust)`
  est la seule garde ; elle lit la confiance du projet dans les réponses de
  l'app (`trust::runtime::app_store`) et n'ouvre que pour un projet approuvé
  dont l'empreinte n'a pas changé, sans dépôt apparu non revu.
- **Inventaire** (`code/trust/inventory.rs`) : `.envrc` (genre
  `environment`), `.githooks/` à côté de `.husky/`, les dossiers nommés par
  `core.hooksPath` listés entiers et nommés dans `GitFacts::hook_folders` ;
  `hooks_unknown` quand on ne sait pas où sont les hooks (inventaire
  incomplet).
- **Revue** : `trust::runs_outside` (liste fermée) marque `FileChange::runs`
  (`code_review/mod.rs::mark_what_runs`) ; `src/lib/code/hunks.ts` met tout
  hunk d'un tel fichier en risque élevé, `CodeReviewPanel.tsx` affiche
  « Runs on your side ».
- **Fusions** : `hermes_bridge/guard.rs` compte toujours ce qui n'est pas à
  l'app (R1) et possède les dossiers `shims/` et `terminal/` du plugin de
  code (exemption fermée `CODE_PLUGIN_SUBFOLDERS`) ; `jailed_git.rs` n'a plus
  qu'un lecteur plafonné, avec l'entrée standard de C3.5.


## Hooks, commandes, agents et références du projet (lots C3.4 et C3.3, addenda d'ADR-0126)

- **Module** : `src-tauri/src/code/ext/` (nouveau, desktop) : `hooks.rs`
  (cinq événements de `.claude/settings.json`, plan et jugement, échec
  fermé), `commands.rs` (commandes du projet, `!cmd` mis de côté),
  `agents.rs` (profil `explore` livré, agents du dossier), `references.rs`
  (copie `https` en lecture seule), `tauri_commands.rs`. Tout passe par
  `code::trust::granted`. L'inventaire de confiance gagne `known_path`.
- **Plugin** `src-tauri/src/hermes/subrosa_code.py` (fork) : `run_hook` (prison,
  groupe à soi, délai), gates du `_pre_tool_call` unique (profil, tour refusé,
  hooks `PreToolUse` après les règles), `pre_llm_call`, `pre_verify`,
  `subagent_start`, `tool_request` pour `delegate_task`.
- **Service** : routes `/hooks/plan`, `/hooks/judge`, `/commands/take`,
  `/agents/profile` derrière `may_act` (`code/service/mod.rs`).
- **Fichiers amont touchés** (à re-fusionner) :
  - `src-tauri/src/lib.rs` : quatre commandes desktop
    `code::ext::tauri_commands::*` dans la liste desktop seulement
    (`tests/shared_commands.rs` les déclare desktop).
  - `src/components/agent/AgentWorkspace.tsx` : appel de
    `projectCommandSubmission` en tête de `prepareComposerSubmission` ; le
    type `PreparedComposerSubmission` déplacé dans
    `src/lib/code/project-commands.ts` (taille inchangée, cliquet).
  - `src/components/agent/composer/categoryChip.ts` et
    `CategorySuggestionList.tsx` : section des commandes du dossier.
  - `src/lib/agent-mentions.ts` : mentions `@alias/`.
  - `src/components/agent/AgentActivityDrawer.tsx`,
    `src/lib/hermes-activity-store.ts`,
    `src/lib/hermes-control-plane/event-classifier.ts` et `events.ts` :
    profil et dépense des sous-agents (`usage` de `subagent.complete`).
  - `src/styles/app.css` : styles du menu et de la dépense.
- **Passe 2 (audit 7,2/10, même jour)** : fusion de `feat/code-plan` (pour
  `spawn_in_run`) ; l'APP exécute les hooks et les `!cmd`
  (`src-tauri/src/hermes_bridge/jailed_run.rs`, nouveau : marque propre, profil
  de prison du runtime lu à son lancement, sortie bornée en flux, fin de run
  par le reaper), routes `/hooks/run`, `/commands/take` (exécution),
  `/session/followed` ; le plugin combine toutes ses portes (`combine`).
  Fichiers amont touchés en plus :
  - `src-tauri/src/hermes_bridge.rs` : la ligne `pub(crate) mod jailed_run;`.
  - `src-tauri/src/hermes_bridge/guard.rs` : résolution de conflit de la
    fusion (les dossiers de plugins comptent ce qui n'était pas à l'app,
    les cales de la confiance comprises).
  Fichiers du fork : `path_confinement.rs` (`.envrc` secret),
  `src/lib/code/profile-mark.json` (grammaire unique de la marque de profil,
  installée à côté du plugin), `code/trust/inventory.rs` (scripts nommés par
  un hook dans l'empreinte, références sur la carte, `v3`).

## Le proxy d'egress par run (lot C4.1, 2026-11-15, ADR-0127)

Un run dont la prison est la sienne (le runtime du CLI de code, les
commandes de son dossier, un moteur externe à venir) n'atteint le réseau
que par un proxy à lui, sur le loopback, avec un port et un jeton propres.
Le profil Seatbelt du run finit sur le refus de toute connexion IP sortante
et du résolveur du système, puis rouvre les seuls ports loopback du run.
Rien dans `june-api/`, aucun patch Hermes géré, aucune migration (les lignes
vont dans `egress_ledger`, migration 021).

- **Fichiers ajoutés** : `src-tauri/src/code/egress_proxy/` (`mod.rs` : le
  run, son environnement, son registre ; `host.rs` : normalisation et
  jokers ; `address.rs` : adresses refusées ; `policy.rs` : la liste du run
  et le jugement ; `tls.rs` : le nom du ClientHello ; `masking.rs` : les
  remplaçants ; `server.rs` : le proxy ; `profile.rs` : la section réseau du
  profil ; `commands.rs` : la carte ; trois fichiers de tests, dont
  `jail_tests.rs` sous la vraie prison), `src-tauri/tests/code_egress_cli.rs`,
  `src/components/code/RunNetwork.tsx`, `src/lib/code/network.ts`,
  `src/test/code-network.test.tsx`, ADR-0127.
- **Repris d'ailleurs** : le design du masquage d'identifiants de
  `anthropics/sandbox-runtime` (Apache-2.0), lu et réimplémenté ; aucune
  ligne de code reprise, donc rien à ajouter à `LICENSE`. La substitution du
  vrai secret n'est pas reprise : elle exige d'intercepter le TLS (ADR-0127,
  point 6).
- **Mesuré** : le runtime épinglé contacte seul `openrouter.ai` (métadonnées
  des modèles) et `pypi.org` (vérification de mise à jour) ; refusés et
  journalisés, ils laissent la porte P4 ouverte pour Hermes.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | `code_run_network` et `code_run_allow_host` dans la liste desktop de `generate_handler!` | Réappliquer les deux lignes |
| `src/locales/{en,fr,de,it,es,pt-BR}.json`, `backend-messages.json` | 29 phrases de la carte et des erreurs (`pnpm i18n:extract`, traduites) | Réappliquer (relancer l'extraction) |

`src-tauri/src/hermes_bridge/headless.rs`, `src-tauri/src/code/cli/`,
`src/components/agent/CodeModeControls.tsx`, `src/styles/code-guards.css`,
`src-tauri/tests/shared_commands.rs`, `tests/fixtures/code_guard_backend.py`,
`CONTEXT.md`, `docs/` sont des fichiers du fork.

### Pièges

- **Le refus après les autorisations, puis le loopback** : SBPL garde la
  dernière règle qui correspond, et un `require-not` qui voudrait épargner
  le loopback le refuse aussi (mesuré). `ends_on_the_runs_network` teste
  l'ordre.
- **`NO_PROXY` contient le loopback** : un client qui va droit sur
  `127.0.0.1` passe à côté du proxy et tombe sur le noyau (seuls les ports
  du run). Pour tester un refus du proxy vers le loopback, `curl --noproxy ""`.
- **Le résolveur fermé** : dans la prison d'un run, seul `localhost` se
  résout ; le proxy résout hors de la prison.

### Passe 2 (2026-11-15, après l'audit indépendant, 7,1/10)

- **Journal complet par construction** : `LedgerSink` (`PoolLedger` pour la
  CLI), une ligne de décision écrite avant l'ouverture, une ligne de
  clôture, tout refus journalisé, journal illisible = refus et run en échec ;
  plus aucun passage par le tampon global `egress_ledger`.
- **Environnement fermé** : `headless::close_the_environment_from` sur
  `child_env::closed` ; `src-tauri/src/child_env.rs` est repris **à
  l'identique** de la branche C5.1 (`feat/code-p5-git`) pour que les deux
  fusions ne se contredisent pas. `jailed_run::Launch.closed` passe la liste
  fermée aux commandes du dossier. `--pass-env` et `--mask-env` déclarent.
- **Les trois hôtes du runtime coupés sans patch** : `.update_check` écrit
  par l'app, `model.context_length` dans la config, `TIRITH_ENABLED=0`.
- **Tests de non-régression** : `egress_proxy/audit_tests.rs` reprend les
  essais de l'audit (`_pilot/audit-c41/essais/audit_c41.rs`).


## Le panneau git et GitHub (lots C5.1 et C5.2, 2026-11-15, addendum d'ADR-0126)

- **Panneau** : `src-tauri/src/code/git_panel/` (statut, indexation par
  fichier, commit, branches, remise) et un onglet « Git » du panneau du mode
  Code (`src/components/code/git/`, `src/lib/code/git.ts`,
  `src/styles/code-git.css`). L'app commite hors prison, au clic seulement ;
  c'est la seule voie de commit d'un run en mode Sandboxed (C2.5).
- **Une seule fabrique** : `repo_git::on_repository` (GIT_DIR et
  GIT_WORK_TREE trouvés par `locate`, `GIT_CEILING_DIRECTORIES`, `NEUTRAL`
  dont `safe.bareRepository=explicit` et `core.fsmonitor=false`,
  `core.hooksPath=/dev/null`, filtres coupés, aucun attribut lu, profil
  Seatbelt de git). Aucun hook, jamais : l'option « lancer mes hooks »
  a été retirée par décision du pilote (un hook est du code du projet que
  l'agent a pu écrire) ; le panneau copie le message seul (« Copier le
  message ») et affiche des commandes fixes, sans donnée, pour commiter
  avec ses hooks depuis son terminal.
- **La revue sert d'indexation** : `code_review_hunk` prend `stage`
  (« Indexer ce que je garde ») ; `hunks::act_with` indexe le hunk dans
  l'index réel avant de le garder (refus s'il ne s'applique pas à l'index).
- **Garde du commit** : `git_panel::gate` refuse tant que la revue montre
  un dépôt apparu, un fichier « Runs on your side » non revu, ou ne peut pas
  le dire (pas de revue, dossier non vérifié, liste coupée).
- **Message proposé** : `git_panel/message.rs` par le sidecar
  (`COMMIT_MESSAGE_PROMPT_VERSION`), fichiers secrets nommés sans contenu.
- **GitHub (C5.2)** : `git_panel/github.rs` par le connecteur GitHub et ses
  règles (Ask par défaut pour l'écriture, empreinte de l'appel confirmé
  revérifiée), table fermée des outils du serveur MCP. Pas de push par
  l'app. Modèle de workflow `/sr` : `docs/templates/subrosa-code-on-comment.yml`
  (auteurs `OWNER`/`MEMBER`/`COLLABORATOR` + droit d'écriture, forks refusés
  avant tout secret), tenu par `src/test/subrosa-code-workflow.test.ts`.
  Les hôtes GitHub étaient déjà déclarés (`egress.rs`).
- **La clé `cdm_` n'atteint jamais l'agent, et ne sort jamais (revue de
  sécurité du modèle, 2026-11-15)** : couche 1, `child_env::scrub` retire
  aussi toute variable dont la VALEUR contient `cdm_` suivi d'au moins huit
  lettres ou chiffres (`holds_provider_key`), quel que soit son nom ; le
  modèle passe la clé par un fichier 0600 lu puis effacé avant le run, et
  seulement dans l'environnement du CLI, qui l'efface à son démarrage.
  Couche 2, l'étape « Check what goes out » cherche la valeur de la clé et
  `cdm_[A-Za-z0-9]{8,}` dans la réponse, les patchs et les messages des
  commits à pousser ; au moindre doute, rien n'est poussé, une phrase fixe
  est postée et le job échoue (verdict absent = retenu).
- **Trois jobs (quatrième revue, 2026-11-15)** : `gate` sans secret,
  `agent` en `contents: read` sans jeton d'écriture qui ne produit qu'un
  artefact de données (diff binaire calculé après un `.git/config` propre,
  réponse), `publish` sur un runner neuf, checkout propre de la base,
  barrière de sortie sur l'artefact (clé, motif `cdm_`, liste fermée de
  chemins : `.git/`, `.github/`, `.gitmodules`, `.gitattributes`, `.husky/`,
  `.githooks/`, `.envrc`, sous-modules), `git apply` sans configuration.
  Runners hébergés par GitHub seulement (liste fermée), sinon éphémères.
  13 mutants du modèle, 13 tués.

- **Campagne de mutation (2026-11-15)** : 18 mutants Rust (`hooksPath`
  rétabli, git sans prison, dépôt apparu et « Runs on your side » ignorés,
  hooks sans confiance, clé par valeur, Ask sans confirmation, plafond
  absent, nom non listé, indexation du hunk sautée, liste noire remise,
  hooks sans revue complète, `left_out` et dépôt imbriqué ignorés, run actif
  ignoré, empreinte ignorée, revérification sautée), 18 tués ; 14 mutants du
  modèle de workflow (auteurs, fork, secret au mauvais pas, jeton gardé,
  `pull_request_target`, commentaire dans un script, droit en lecture, motif
  et valeur de la clé non cherchés, push ou réponse sans verdict, fichier de
  clé laissé, clé dans l'étape du run), 14 tués. Journaux dans
  `.worktrees/_pilot/p5/`.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/lib.rs` | `code::git_panel::*` (sept commandes) dans la liste desktop | Réappliquer |
| `src-tauri/tests/shared_commands.rs` | Les sept commandes déclarées une par une (`NAMES`) | Réappliquer |
| `src-tauri/src/code/repo_git.rs` | `on_repository`, `filtered_paths`, `person_identity` | Réappliquer |
| `src-tauri/src/code/repo_git_global.rs` | `user.name`, `user.email`, `commit.gpgSign` lus | Réappliquer |
| `src-tauri/src/code/repo_git_jail.rs` | `git_program_unjailed` | Réappliquer |
| `src-tauri/src/child_env.rs` | `closed` (liste blanche fermée du git sans prison) ; `holds_provider_key` : une valeur qui contient une clé `cdm_` est retirée de l'environnement des enfants, quel que soit le nom | Réappliquer |
| `src-tauri/src/code_review/{mod,hunks}.rs` | `stage` dans la requête de hunk, `act_with`, `stage_tests.rs` | Réappliquer |
| `src/components/agent/CodeModeControls.tsx` | Bouton et onglet « Git » | Réappliquer |
| `src/components/code/review/HunkReview.tsx`, `src/lib/code/hunk-review.ts` | « Stage what I keep » | Réappliquer |
| `src/lib/code/dock.ts` | Onglet `git` | Réappliquer |

## Le panneau git, passe 2 (audit de P5, 2026-11-15)

- **D1 et D7, sans objet** : l'option « lancer mes hooks pour ce commit »
  est retirée (décision du pilote après trois revues de la référence) ; le
  panneau commite toujours avec `core.hooksPath=/dev/null` sous le profil
  de git, et dit « Sub Rosa commite sans les hooks du dépôt. Pour les
  lancer, commitez depuis votre terminal. », avec « Copier le message »
  et des commandes fixes (`git commit`, `git commit -F -`).
- **D2** : profil Seatbelt de git, `process-exec` limité au binaire et à
  `libexec/git-core` (`repo_git_jail::exec_list`) ; `NEUTRAL` complété en
  profondeur ; « Not sandboxed » et double clic hors macOS.
- **D3** : commentaire de PR en bloc JSON à délimiteur aléatoire, auteur et
  association, brouillon pour un auteur sans droit d'écriture.
- **D4 à D8** : écritures de la table toujours demandées ; runbook
  `docs/runbooks/code-p5-gate.md` ; une seule liste blanche
  (`child_env::closed`, aussi pour le terminal et tout git de l'app hors
  Windows) ; tests des branches fermées M3, M4, M6.

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/code/repo_git.rs` | `NEUTRAL` complété, liste blanche dans `base`, `filtered_answer` | Réappliquer |
| `src-tauri/src/code/repo_git_jail.rs` | `exec_list` (liste fermée de programmes) | Réappliquer |
| `src-tauri/src/code/surface/terminal.rs` | Environnement par `child_env::closed`, `SYSTEM_PATH` réexporté | Réappliquer |
| `src-tauri/src/child_env.rs` | `passes_shell`, `closed_name` | Réappliquer |

## Copie d'une référence par la fabrique git (fusion de P5, 2026-11-15)

- `src-tauri/src/code/ext/references.rs` : `clone_command` passe par
  `repo_git::for_clone` (variante de clone de la fabrique), plus de `git`
  du `PATH`. `repo_git_jail::Jail::https_out` ouvre au profil de git le
  seul TCP 443 et le résolveur système, pour un clone `https` seulement.

## `lib.rs` sous le cliquet de taille (fusion de P5, 2026-11-16)

- `src-tauri/src/lib.rs` : son module `tests` (instance unique, menu de
  fermeture d'onglet) déplacé tel quel dans `src-tauri/src/lib_tests.rs`
  (`#[path]`), pour que les commandes de P5 et de C4.1 tiennent sous les
  2 000 lignes. Re-fusion : garder le `#[path]`, reporter dans
  `lib_tests.rs` un test qu'upstream ajouterait au module.
- Fusion de main 1.97.5 (2026-12-06) : `repair_agent_task_statuses_on_app_start`
  passe telle quelle dans `src-tauri/src/background.rs` (appel
  `background::repair_agent_task_statuses_on_app_start(app)` dans `setup`),
  pour que les deux modules et les commandes de l'export de note tiennent sous
  la taille tenue de `lib.rs` (1 987). Re-fusion : un changement upstream de
  cette fonction se reporte dans `background.rs`.


## Le client ACP et Claude Code (lot C4.3, 2026-11-16, addenda d'ADR-0127 et d'ADR-0128)

`subrosa-code run --engine claude-code` fait travailler Claude Code par son
adaptateur ACP, comme un run : sous la prison du CLI (`spawn_in_run`, marque,
session à part), derrière le proxy d'egress du run, avec l'environnement en
liste fermée, le jeton de run du passe-plat (jamais la clé `cdm_`) et sa
télémétrie coupée. Ses demandes de permission passent par les règles (C3.1),
la confiance (C3.2) et les hooks du projet (C3.4), une seule action où refuser
l'emporte ; ses écritures sont des pas de la timeline (C1.2). Rien dans
`june-api/`, aucun patch Hermes, aucune migration, aucune phrase `tr!` nouvelle
(les messages du CLI sont en anglais comme les autres).

- **Adaptateur (dépendance de la personne, pas du dépôt)** :
  `@agentclientprotocol/claude-agent-acp` **0.107.0**, licence **Apache-2.0**
  (fichier `LICENSE` du paquet, vérifié le 2026-11-16), qui embarque
  `@anthropic-ai/claude-agent-sdk` 0.3.323 et le binaire Claude Code
  **2.1.323** (licence propriétaire d'Anthropic, « SEE LICENSE IN README.md » :
  rien n'en est copié ni distribué). Installé par npm hors du dépôt, désigné par
  `SUBROSA_CLAUDE_AGENT_ACP` ; version minimale vérifiée au lancement
  (`acp::MIN_ADAPTER_VERSION`). Aucun code de l'adaptateur n'est repris.
- **Fichiers ajoutés** : `src-tauri/src/code/acp/` (`mod.rs` adaptateur et
  `node`, `wire.rs` JSON-RPC, `client.rs` connexion, `updates.rs` vers
  `CodeEvent`, `permission.rs` + `permission_tests.rs` règles/hooks/une action,
  `settings.rs` réglages injectés et variables, `diagnostics.rs` hook
  `PostToolUse`), `src-tauri/src/code/cli/engine_run.rs` (le pilote),
  `src-tauri/src/hermes_bridge/headless/engine.rs` (le processus sous la
  prison) et `engine_jail_tests.rs` (sous `sandbox-exec`, ignoré par défaut).
- **Fichiers du fork modifiés** : `code/mod.rs`, `code/cli/{args,mod,run,timeline}.rs`
  (`--engine`, visibilité, `attach_engine`, `begin_call`/`end_call`),
  `code/anthropic_passthrough.rs` (`start_with_key`, `port`, `Grant.max_output`),
  `hermes_bridge/headless.rs` (`mod engine;`), `scripts/code-eval/codeeval/engines.py`
  (moteur `claude-code` du banc), ADR-0127 et 0128 (addenda), `docs/code-cli.md`,
  `docs/parity/code.md`.

### Fichiers upstream modifiés

Aucun.

### Revue de sécurité (2026-11-16, trois défauts moyens corrigés)

Dossier de configuration neuf par run (`acp/config.rs`, transcriptions
copiées hors de la prison depuis une liste fermée), un seul résolveur de
chemins (celui des règles ; `~user` demande), schéma fermé par outil et
motifs de `Glob`/`Grep` jugés comme des chemins. Troisième addendum
d'ADR-0128.

### Pièges

- La demande de permission de l'adaptateur ne nomme l'outil que pour un
  sous-agent ou un outil MCP : le nom vient de l'annonce `tool_call` qui la
  précède (`Translator::call_name`). Sans nom, refus.
- Claude Code range les fichiers de son shell dans `/private/tmp/claude-<uid>`,
  que la prison refuse (`EPERM` sur chaque `Bash`) : `CLAUDE_CODE_TMPDIR` pointe
  sur le dossier temporaire de la prison.
- `settingSources: []` coupe aussi le `CLAUDE.md` du projet : l'app l'ajoute au
  prompt système pour un dossier de confiance (64 Kio au plus).
- Le Python de python.org n'a pas de certificats : les lectures de `/v1/credits`
  et `/buyer/usage` du lot passent par `curl -K -` (la clé sur l'entrée standard).
- `/buyer/usage` écrit `created_at` en `AAAA-MM-JJ HH:MM:SS` (UTC), sans `T` ni `Z`.

### Passe 2 (2026-11-16, après l'audit indépendant, 6,5/10)

- **Liste fermée d'outils** : `options.tools` = Bash, Read, Edit, Write, NotebookEdit,
  Agent ; le passe-plat refuse une requête qui en offre un autre (`OpenRun::tools`,
  `PassStats::tools_refused`) et le run s'arrête ; dix interrupteurs d'outils de
  Claude Code en ceinture. Les outils de Claude Code 2.1.323 **exclus** : CronCreate,
  CronDelete, CronList, EnterPlanMode, EnterWorktree, ExitPlanMode, ExitWorktree,
  ListAgents, Monitor, ReportFindings, ScheduleWakeup, SendMessage, Skill, TaskStop,
  Workflow (et WebFetch, WebSearch).
- **Mode imposé** : `session/set_mode default` si la session s'ouvre autrement,
  arrêt sur toute bascule.
- **Garde de vie** : `subrosa-code __engine-watch <marque> <dossier>` (interne),
  hors prison, balaie le run du moteur quand le CLI meurt.
- **Règles** : `git reflog -*` autorisé par défaut (lecture ; `expire`, `delete`,
  `exists` demandés).
- **Fichiers ajoutés** : `cli/engine_run_tests.rs`, `tests/code_acp_cli.rs`,
  `tests/fixtures/acp_fake_agent.mjs`. Fichiers upstream modifiés :
  `src/locales/*.json` et `backend-messages.json` (deux phrases, extracteur puis
  traduction). Réappliquer en relançant l'extraction.
- **Pièges** : le `toolName` n'est dans la demande de permission que pour un
  sous-agent ; `tracing` n'est pas initialisé dans le CLI (d'où
  `passthrough::log_to_stderr`) ; `CARGO_BIN_EXE_subrosa-code` pointe dans la cible
  partagée, à reconstruire avant `tests/code_acp_cli.rs`.

### Passe courte avant la fusion (2026-11-16, contre-vérification 9,5/10)

- **P2-X1, règles C3.1** : écrire (ou déplacer, supprimer) un fichier que lit ou exécute
  seul un agent ou un outil demande toujours (`agent_config`, liste fermée
  `rules::paths::AGENT_CONFIG_*`, addendum d'ADR-0126) ; `package.json` et `Makefile`
  exclus exprès ; dans `.subrosa`, seuls `rules.json` et `hooks.json` (le plan du mode Plan reste écrit sans demande). Phrase de la carte dans `src/lib/code/rule-approval.ts` (six langues).
- **P2-B1** : le passe-plat ferme le jeton du run au premier outil hors liste et
  réveille le pilote (`halted`) ; échec du run.
- **P2-B3** : session sans mode (bout en bout) et casse des noms d'outils (passe-plat).
- `tests/code_acp_cli.rs` accepte `SUBROSA_CODE_BIN` (une copie du binaire : la cible
  partagée est reconstruite par d'autres lots entre une compilation et un test).

### `agent_config` après sa revue de sécurité (2026-11-16)

Destination d'une copie, d'un déplacement ou d'un lien (`dest/basename(src)`, l'arbre
d'un dossier), dossier d'une paire (`.github`, `.vscode`, `.subrosa`, `.config`), noms
non ASCII (joker d'une à trois lettres), hors projet (`~/.claude`, `~/.claude.json`,
`~/.config/opencode`, `CLAUDE.md` d'un parent), liens (nom écrit et cible réelle).
Prison de la vue git : `(deny signal)` + `(allow signal (target same-sandbox))`, comme
C4.1b. Addendum d'ADR-0126. Aucun fichier upstream touché.

## Le runtime propre au mode Code et le dossier de données fermé (lot C4.1b, 2026-11-15, addenda d'ADR-0127 et ADR-0140)

Deux constats de l'audit de C4.1 : un programme emprisonné lisait la base de
l'app (`notes.sqlite3` : notes et mémoires), et le mode Code d'un chat
tournait dans le runtime partagé, sans le proxy d'egress de son run. Rien
dans `june-api/`, aucun patch Hermes géré, aucune migration.

- **Le dossier de données fermé** : `sandbox_profile.rs` refuse lecture et
  écriture de tout `<app data>` (`push_app_data`), juste après la base de la
  prison d'écriture, puis rouvre en lecture une liste fermée construite par
  `data_reads` seule : la maison du runtime, son installation, `hermes-mcp/`
  (scripts des serveurs intégrés et coordonnées du proxy), les skills de la
  maison partagée, le dossier de réponses du lecteur ponctuel, les copies en
  lecture seule des références d'un projet (`code-references`), et la galerie
  du Studio (`studio-media`) pour le seul runtime partagé (les outils média
  du chat rendent et reprennent ces chemins). Les profils de
  l'app passent par `app_jail_profile` (un seul constructeur pour le runtime
  partagé, le runtime du mode Code, le lecteur et leurs tests) ; le CLI
  ferme son `--data-dir` de la même façon.
- **Le relais des notes** (`hermes_bridge/context_relay.rs`,
  `hermes/june_context_relay.py`) : le serveur `june_context` tourne hors de
  la prison, lancé par l'app sous son propre profil
  (`hermes-context-mcp.sb`), et la prison le joint par la boucle locale avec
  un jeton ; un profil ne peut pas être resserré depuis la prison
  (`sandbox_apply` refusé, mesuré).
- **Le runtime propre** (`hermes_bridge/code_runtime.rs`, commande
  `code_runtime_connect`) : un processus par chat en mode Code, lancé par
  `spawn_in_run`, avec son profil (réseau du run en dernier), son proxy
  d'egress (registre dans la base de l'app), un environnement fermé, les trois
  hôtes du runtime coupés (`TIRITH_ENABLED=0`, `.update_check`, et ses deux
  caches de modèles écrits par l'app : `context_length_cache.yaml` et
  `cache/openrouter_model_metadata.json`, `model.context_length` étant
  impossible dans une config partagée) ; arrêté par le reaper à l'arrêt du mode Code et à
  la sortie de l'app. Deux au plus.
- **Le front** : `src/lib/code/runtime.ts`, `useHermesGateways`
  (`gatewayForSession`, `hasOwnRuntime`, `resolveRuntimeSession` qui reprend
  le chat sur son runtime, `session.active_list` demandé aussi aux runtimes
  propres), `useSessionActivity` (`unreachableSessions`).
- **La config partagée** : les deux runtimes lisent le même `config.yaml`
  (rechargé quand il change) ; `code::trust::runtime::home_trusted` ne le
  façonne « de confiance » que si tous les runtimes de la maison le sont.

### Fichiers upstream modifiés

| Fichier | Changement | Re-merge |
|---|---|---|
| `src-tauri/src/hermes_bridge.rs` | `pub(crate) mod code_runtime;`, `mod context_relay;`, `relay: None` dans `sync_june_context_mcp` et le constructeur de test, `context_relay::for_home` en tête de `sync_hermes_config` | Réappliquer les cinq lignes |
| `src-tauri/src/lib.rs` | `code_runtime_connect` dans la liste desktop de `generate_handler!`, `code_runtime::stop_all()` dans `RunEvent::Exit` | Réappliquer les deux lignes |
| `src/components/agent/AgentWorkspace.tsx` | `gatewayForSession` aux quatre appels par session (reprise des abonnements, envoi, compression), `hasOwnRuntime` sur le chemin d'une session créée, un commentaire resserré (cliquet de taille) | Réappliquer les appels ; garder le fichier sous son plafond |
| `src/locales/{en,fr,de,it,es,pt-BR}.json`, `backend-messages.json` | 2 phrases d'erreur (`pnpm i18n:extract`, traduites) | Relancer l'extraction |

### Pièges

- **L'ordre** : le refus du dossier de données vient avant toute autorisation
  d'écriture qui le traverse (l'état du runtime), sinon il l'emporterait sur
  elles ; aucune règle après lui n'autorise une lecture. Testé
  (`sandbox_profile_data_tests.rs`).
- **Le jeton du relais** est dans `config.yaml`, que les commandes de l'agent
  peuvent lire : elles peuvent interroger les outils du serveur des notes
  (comme elles pouvaient déjà le proxy du fournisseur), jamais lire le
  fichier.
- **Ne jamais réécrire `config.yaml` de la maison bac à sable avec la
  confiance d'un seul dossier** : passer par `shape_config` (donc
  `home_trusted`).

### Passe 2 (2026-11-16, après l'audit indépendant, 6,4/10, et la revue de sécurité)

- **Une maison par run du mode Code** (`<data>/hermes-code-<run id>`) : config
  rendue pour elle seule (`code_runtime::render_config`), son `state.db`
  ne tient que sa conversation, ses caches, skills et soul. Sa prison
  (`JailKind::CodeRuntime`) n'ouvre que cette maison, son installation et
  les références : jamais `hermes-sandboxed`, `hermes/`, `hermes-mcp/`
  (le jeton du proxy partagé), la galerie ni la maison d'un autre run.
- **La conversation entre et sort par l'app**, par l'export et l'import du
  runtime lui-même (`subrosa_admin.py`, ops `export_session` et
  `replace_session`), chaque fois sous une prison de lecteur ; la webview
  la lit dans la maison du run pendant le mode Code
  (`home_split::api_json` → `code_runtime::route_for`). À l'arrêt du mode
  Code : rendue à la maison bac à sable, puis la maison supprimée ; balayage
  et borne (`sweep_homes`, `MAX_KEPT_HOMES`).
- **Ses jetons** : un proxy de complétion à lui
  (`headless::start_provider_proxy_for_app`, `/v1/models` et
  `/v1/chat/completions` seulement), un jeton de relais à lui vers un
  serveur des notes `--scope=read-only`.
- **Le relais** : jetons par runtime (`register`, `revoke`), salle d'attente
  (500 ms, 8 en attente, la plus ancienne évincée), 3 serveurs par jeton ;
  profil du serveur plus étroit que la prison (maison de la personne
  refusée, exec de l'interpréteur seul, mach en liste, aucun signal).
- **Tous les dossiers `xyz.carpediem.subrosa*`** refusés
  (`sandbox_profile::every_builds_data`).
- **Aiguillage fermé** (`code_runtime::decide`), sortie sérialisée
  (`code_runtime::stopping`), la récupération du socket d'un runtime Code ne
  touche que son chat (`use-hermes-gateways.ts`).
- Le registre de confiance partagée de la passe 1 est retiré : chaque
  maison a sa config.

| Fichier upstream | Changement | Re-merge |
|---|---|---|
| `src/locales/*.json`, `backend-messages.json` | 8 phrases de plus (refus de l'aiguillage, carte) | Relancer l'extraction |

### Passe 3 (2026-11-16, après la contre-vérification, 6,8/10)

- **Le retour de la conversation ne fait plus confiance à la prison**
  (`hermes_bridge/code_handoff.rs`) : au take_in, l'app écrit hors de
  toute prison (`<data>/code-handoff/<run id>.json`) les ids donnés, le
  parent de chacun et la révision de la conversation ; au retour, seuls
  ces ids (même parent) et les ids nouveaux rattachés à eux passent, les
  messages doivent appartenir à leur session, liste blanche des champs ;
  sinon refus entier, journal, export du run archivé
  (`code-handoff/archive/`). `subrosa_admin.py` remplace les ids que l'app
  nomme (`given`) et remet l'ancien en place si l'import échoue.
- **Révision** : une conversation qui a avancé hors du mode Code (ou
  supprimée) n'est jamais écrasée ; la version de l'app reste.
- **Arrêt et démarrage sérialisés** (`stop_under_lock`, relecture dans
  `connect`, `register` refuse un runtime lancé pendant un arrêt).
- **Balayage** au lancement (`background::sweep` →
  `code_runtime::sweep_left_homes`) : toute maison sans runtime est rendue
  puis supprimée, celle d'un run `running` comprise.
- **Proxy de complétion** : liste fermée de champs
  (`hermes_bridge/completion_fields.rs`, pour l'app et la CLI) ; la maison
  servie est fixée au lancement (marques secrètes lues pour elle, jamais
  l'en-tête) ; la marque secrète suit la conversation au take_in et au
  retour (`code_handoff::carry_marks`).
- **Relais** : un écouteur par runtime du mode Code (`context_relay::OwnRelay`),
  première connexion d'un jeton réservée, 2 places pour le reste.
- **Dossier du runtime** accepté seulement s'il en est un
  (`sandbox_profile::runtime_dir_admissible`) ; **signaux** :
  `(deny signal)` + `(allow signal (target same-sandbox))` dans toutes les
  prisons et le serveur des notes.
- Aucune phrase nouvelle pour la webview (les refus du retour vont au
  journal) ; la CLI a un refus de plus (`code_runtime_folder_refused`).

### Passe 4 (2026-11-16, après la contre-vérification, 8,5/10)

- **Le proxy d'un run ne lit aucune identité dans la requête**
  (`provider_proxy::RunScope`, `secret_sessions::run_refusal`) : sa maison
  et sa session viennent de l'app ; conversation marquée → toute requête
  retenue vers le TEE, quelle que soit la session nommée. Le service range
  la marque d'un run dans la maison que l'app lui a faite
  (`code_runtime::home_of_run`).
- **Messages en liste fermée** (`completion_fields`) : clés de message,
  parties `text` / `image_url` en `data:` / `input_audio` en données, tout
  autre type refusé ; `tool_choice` limité aux fonctions déclarées.
- **`RLIMIT_NOFILE` = 1024**, doux et dur, dans `own_session` (toutes les
  prisons et le serveur des notes).
- Tests de la suite pour les mutants Q4 et P3 de l'auditeur.
- Suite (contre-vérif 9,0) : le proxy du CLI reçoit le `RunScope` de son run
  (`code::cli::run::cli_completion_proxy`, `code_runtime::file_run_home`) ;
  rôles de message en liste fermée (`system`, `developer`, `user`,
  `assistant`, `tool`).

## Les runs suivis depuis le téléphone (lot C6.1, 2026-11-16, ADR-0130)

Un run de code se suit depuis le téléphone par son **miroir de run**, une ligne
`code_run_mirrors` (migration 088) synchronisée scellée dans la classe existante
`artifact`, jamais par un relais ni par un socket.

- **Fichiers ajoutés** : `src-tauri/src/code/mirror.rs` (partagé : écriture côté
  bureau, lecture et contrôle d'arrivée partout) et `mirror_tests.rs`,
  `src-tauri/migrations/088_code_run_mirrors.sql` (table + déclencheur qui efface
  le miroir d'un run effacé), `src-tauri/src/account/sync_code_runs_tests.rs`
  (banc deux appareils : latence par l'attente, pierre tombale, miroir refusé),
  `src/test/code-run-mirrors-no-polling.test.ts`, l'ADR-0130.
- **Fichiers fork modifiés** : `code/runs.rs` (chaque écriture rafraîchit le
  miroir, au mieux), `code/event.rs` (`LineWriter::run_id`), `code/cli/run.rs`,
  `code/cli/engine_run.rs` (l'émetteur passe chaque événement à
  `mirror::observe`), `code/cli/timeline.rs` (`follow_phases`),
  `account/sync_tables.rs` (la table), `account/sync.rs` (`admit_row` à
  l'arrivée, `JOINED_LATE`), `db/migrations.rs` (088 rejouée par
  `split_sql_statements`, à cause du déclencheur), `lib.rs`
  (`code::mirror::code_run_mirrors_list` dans les DEUX listes).
- **Ce que le miroir ne dit jamais** : un chemin absolu, un mot en forme de jeton,
  un diff, une transcription, un contenu. Le rédacteur vérifie sa propre ligne avec
  le contrôle du receveur ; le receveur refuse (`sync_format_invalid`, révision
  parquée) ce que le rédacteur n'aurait pas pu écrire. Échoue fermé.
- **Bornes** : 20 dernières étapes, 3 noms relatifs par étape, résumé ≤ 8 Kio,
  ligne ≤ 16 Kio, coût au centime, rien d'écrit quand rien ne change.
- **Téléphone** : pas encore d'écran (C6.3). L'API est la commande partagée
  `code_run_mirrors_list` ; l'écran relira sur `subrosa://sync-updated`, que
  l'attente longue déclenche (ADR-0109). Le test anti-sondage échoue si un lecteur
  du miroir utilise `setInterval`/`setTimeout` ou n'écoute pas la synchro.
- **Phase** : `working`, `waiting`, `idle`, `ended`, tirée des CodeEvent par le CLI
  (une `watch` qui ne garde que la dernière). Les runs du chat de l'app restent
  `working` jusqu'à leur fin ; C6.2 posera `waiting` avec la ligne d'approbation.
- **Migration** : 088 prise hors de la plage du plan (085 réservée à C6.2).

### Passe 2 après l'audit (2026-11-16, 5,25/10)

- **E1, la cause de fond** : une ligne reçue que le schéma refuse (contrainte,
  type, plage, taille ; codes SQLite 19, 20, 25, 18 lus par
  `account/sync_issues.rs::refused_by_schema`) est MISE DE CÔTÉ par `admit`
  comme une ligne mal formée, quelle que soit la classe ; avant, elle sortait en
  `storage_unavailable` et gelait la synchro du compte entier. Addendum
  d'ADR-0109. Test par classe : `a_row_the_schema_refuses_is_set_aside_in_every_class`.
- **Le miroir** est découpé : `code/mirror.rs` (types, liste, commande),
  `mirror/filters.rs` (les `safe_*`, chemins et jetons), `mirror/admit.rs` (liste
  fermée colonnes / types / bornes, identique pour l'émetteur et le receveur),
  `mirror/writer.rs` (bureau : une transaction `BEGIN IMMEDIATE`, au plus une
  écriture par 30 s hors changement de statut ou de phase, coût aux 5 cents,
  `account::poke` quand la phase ou le statut bouge). `list()` saute une ligne
  qui ne se décode pas.
- **Temporaire** : colonne `code_runs.temporary` (088), posée à la création et
  dès que la discussion est vue temporaire ; une discussion introuvable vaut
  temporaire pour un run de l'app.
- **Porte de version** : `account/code_runs.rs` (`MIRRORS_SINCE` = 1.98.0,
  colonne `account_storage_state.mirrors_ready` en 088, ouverte par
  `storage::refresh_gate` avec celle du format compact) ; à l'ouverture, chaque
  miroir part une fois. ⚠️ Une release coupée avant la fusion de C6.1 ne doit pas
  porter 1.98.0.
- **Pierre tombale** : un miroir jamais scellé puis effacé n'envoie rien
  (déclencheur `account_sync_code_run_mirrors_forget`).
- **Vitest anti-sondage** : suit les imports de tout module qui lit le miroir et
  refuse minuteur ou boucle ; dans `src/lib/tauri.ts`, seules les déclarations qui
  touchent le miroir sont jugées.

### Passe 3 (2026-11-16, contre-vérification 9,0/10)

- **Vitest anti-sondage = liste fermée** : un module qui lit le miroir (atteint par
  import, réexport, `export *`, `import()` dynamique, extension `.js` ou non) n'arme
  aucun minuteur et n'importe que d'un autre lecteur, de `react` et des deux modules
  de l'API Tauri, ou de `src/lib/tauri.ts`, `src/lib/i18n.ts`,
  `src/lib/account-sync-events.ts` (vérifiés sans minuteur). C6.3 fait grandir la
  liste en revue.
- **Fin de tour** : `code_timeline_turn_ended` (desktop, reçoit maintenant
  l'`AppHandle`) appelle `code::mirror::flush`, qui écrit le miroir sans attendre
  les 30 s et réveille la passe.
- **Dates** : 10 minutes d'avance au plus (`MAX_AHEAD_MINUTES`).
- **Porte de version** : `MIRRORS_SINCE` testée contre la version du paquet
  (`account::code_runs::tests`) : relever le paquet au-dessus de 1.97.1 sans
  atteindre la constante fait échouer le test.

## opencode comme moteur, et le choix du moteur (lots C4.4 et C4.5, 2026-11-17, addenda d'ADR-0127 et d'ADR-0128)

`subrosa-code run --engine opencode` fait travailler opencode par `opencode acp`,
avec le client ACP de C4.3 (aucune copie) : même prison, même proxy d'egress,
même environnement en liste fermée, même veille hors prison, mêmes règles,
confiance et timeline. Son modèle est le proxy de complétion du run (C4.1b) et le
backend du run, avec le jeton du run, jamais la clé `cdm_`. Rien dans `june-api/`,
aucun patch Hermes, aucune migration.

- **opencode (dépendance de la personne, pas du dépôt)** : paquet npm `opencode-ai`
  **1.19.5**, licence **MIT** (fichier `LICENSE` du paquet, « Copyright (c) 2025
  opencode », vérifié le 2026-11-17), binaire Bun `opencode-darwin-arm64` 1.19.5.
  Installé par npm hors du dépôt (pour le lot : `_pilot/p4-opencode/tools/`),
  trouvé sur le `PATH` ou désigné par `SUBROSA_OPENCODE` ; version minimale
  vérifiée au manifeste avant le lancement et au `initialize` (`agentInfo`).
  Aucun code d'opencode n'est repris.
- **Fichiers ajoutés** : `src-tauri/src/code/acp/opencode.rs` (+ `opencode_tests.rs`),
  `src-tauri/src/code/acp/engines.rs` (détection, C4.5), `src-tauri/tests/code_opencode_cli.rs`.
- **Fichiers du fork modifiés** : `code/acp/{mod,config,permission,updates}.rs`,
  `code/cli/{engine_run,run,args,budget,mod}.rs`, `hermes_bridge/headless.rs`
  (`EngineGate`, `start_gated_completion_proxy`), `hermes_bridge/headless/engine.rs`
  (moteurs nommés, liste fermée des variables `OPENCODE_*`), `engine_jail_tests.rs`,
  `tests/fixtures/code_guard_backend.py` (scénarios `oc-*`),
  `scripts/code-eval/codeeval/engines.py` (moteur `opencode` du banc) et son test,
  `docs/code-cli.md`, ADR-0127 et 0128 (addenda).

### Fichiers upstream modifiés (C4.5 : l'option « Agent CLI access » retirée)

| Fichier | Changement | Réappliquer |
|---|---|---|
| `src-tauri/src/hermes_bridge.rs` | `JUNE_SOUL_CLI_BLOCKED_MD` ne nomme plus le jeton `[REQUEST:AGENT_CLI_ACCESS]` et renvoie vers `--engine claude-code`/`opencode` ; commandes `hermes_agent_cli_access` et `set_hermes_agent_cli_access` supprimées ; `agent_cli_access_enabled` répond toujours `false` et supprime l'ancien drapeau (`retire_agent_cli_access`, testé, lien jamais suivi) | Oui ; ne pas reprendre un retour de l'option d'upstream |
| `src-tauri/src/hermes_bridge/sandbox_profile.rs` | `RUNTIME_STATE_DIRS` en `pub(crate)` (le test de C4.4 vérifie que le dossier de configuration d'opencode n'en est pas) | Oui |
| `src-tauri/src/lib.rs` | les deux commandes retirées de la liste desktop | Oui |
| `src/components/settings/AgentSettingsSection.tsx` | la ligne « Agent CLI access » et son interrupteur deviennent « Coding CLIs as engines », sans interrupteur | Oui |
| `src/components/agent/AgentWorkspace.tsx` | la carte du jeton ne propose plus rien : elle dit ce qui a remplacé l'option (anciennes transcriptions) ; plomberie d'activation supprimée | Oui |
| `src/lib/tauri.ts`, `src/lib/agent-cli-access.ts` | enveloppes IPC et message d'activation supprimés | Oui |
| `src/locales/*.json`, `backend-messages.json` | phrases ajoutées et retirées par l'extracteur, puis traduites | Relancer l'extraction |
| `src/test/agent-workspace.test.tsx`, `src/test/app-settings.test.tsx` | tests de l'ancienne option remplacés | Oui |

Le paramètre `agent_cli_access` et la section du profil qu'il commandait restent
(code upstream, ré-fusion plus simple) ; la production ne passe jamais `true`.
Réglages existants : le fichier `agent-cli-access` est supprimé au premier lancement
d'un runtime, et l'accès qu'il ouvrait ne l'est plus pour personne.

### Pièges

- opencode envoie ses demandes de permission sans l'outil ni ses arguments (une
  lecture arrive avec `rawInput: {}`) : le client juge l'appel tel que la mise à jour
  `in_progress` l'a annoncé (`Translator::call_input`), une seule fois même quand
  opencode demande deux fois (`external_directory` puis l'outil).
- `Npm.install` d'opencode installe `@opencode-ai/plugin` dans chaque dossier de
  configuration (contact de `registry.npmjs.org`) : il ne le fait pas quand le
  dossier n'est pas inscriptible ou quand `node_modules`, `package.json` et
  `package-lock.json` le listent déjà ; l'app fait les deux.
- opencode ne développe pas `~` : `~/x` est `<dossier>/~/x` (jugé tel, et demandé).
- Pour un modèle dont l'identifiant contient `gpt-`, opencode remplace `edit`/`write`
  par `apply_patch`, hors liste : le proxy refuse et le run s'arrête (fermé).
- opencode demande parfois la permission AVANT d'annoncer l'entrée de l'appel (mesuré
  au banc réel) : la demande attend l'entrée (10 s au plus), puis elle est refusée.
- `opencode acp` lance son propre serveur HTTP local et s'y connecte : port choisi par
  le CLI (`--hostname 127.0.0.1 --port`), accordé dans le profil en écoute et en
  connexion, mot de passe aléatoire du run (`OPENCODE_SERVER_PASSWORD`).
- opencode écrit `.gitignore` dans son dossier de configuration s'il manque, et meurt
  sur un refus de la prison : l'app l'écrit d'abord (même contenu).
- opencode ajoute `cwd` (son dossier) aux arguments annoncés d'un `bash` : admis
  seulement s'il nomme le dossier du run.
- Mesures du lot (2026-11-17, `kimi-k2-7-code`) : 0,3157 $ ; comptage à +0,0002 % et
  +0,0036 % de `/buyer/usage`, appel par appel ; 0 ligne d'egress ; 19 mutants sur 19
  (second addendum d'ADR-0128 du jour).

### Passe 2 (2026-11-17, après l'audit, 6,4/10)

- **Config gérée de la machine** : `/Library/Application Support/opencode/` et
  `ai.opencode.managed.plist` (`/Library/Managed Preferences/[<user>/]`) passent après celle de
  l'app : départ refusé s'ils existent, lecture refusée par la prison, `engines` le dit.
- **Commandes du run** : `$SHELL` = un `zsh` de l'app (`config-runs/<run>/shell/zsh`) qui retire
  `OPENCODE_SERVER_PASSWORD` et `OPENCODE_CONFIG_CONTENT` ; `HOME` vide en lecture seule
  (`config-runs/<run>/home`).
- **Veille hors prison** : arrête aussi le backend du run (enregistrement `june-api.pid`) ; les
  runs Hermes du CLI ont la même veille (`start_watch`, nom `hermes`).
- **Fichiers ajoutés** : `tests/fixtures/opencode_fake_agent.mjs` (faux `opencode acp`, lancé par
  un petit binaire natif que le test compile avec `cc`), `tests/fixtures/opencode_probe.sh`.
- **Fichier upstream modifié** : `src/locales/fr.json` (« exécution de code »).
- Score « au bruit près » : Hermes 4/5 (0,1546 $), opencode 3/5, même modèle, mêmes tâches.

## L'approbation depuis le téléphone (lot C6.2, 2026-11-17, addendum d'ADR-0130)

Une approbation qu'un run de l'app attend se donne depuis le téléphone : une
**demande** scellée part vers le téléphone, une **décision** signée par la **clé
d'approbation** du téléphone (Secure Enclave derrière Face ID) revient, et le
bureau ne l'applique que si elle correspond à SON propre enregistrement.

- **Fichiers ajoutés** : `src-tauri/src/code/approvals/` (`mod.rs` partagé :
  hachage de liaison, vérification, listes fermées d'arrivée, côté téléphone
  et commandes ; `desk.rs` bureau : candidat, enregistrement, réclamation,
  clôture, `settle` ; `device_key.rs` : clé Secure Enclave iOS, rien ailleurs ;
  `tests.rs`, `plugin_tests.rs`), `src-tauri/migrations/085_code_approvals.sql`,
  `src-tauri/src/account/sync_code_approvals_tests.rs` (banc deux appareils et
  latence).
- **Fichiers upstream modifiés** :
  - `src-tauri/src/hermes_bridge.rs` : le bloc `approvals:` de la config rendue
    vient de `code::approvals::HERMES_APPROVALS` (`{HERMES_APPROVALS}`, avec
    `timeout: 2700`), un `use` en tête ; le fichier ne grossit pas (cliquet de
    taille). Au re-merge : garder le bloc dans la constante, pas dans le texte.
  - `src-tauri/src/lib.rs` : les cinq commandes `code::approvals::code_approval_*`
    dans les DEUX listes `generate_handler!`.
  - `src-tauri/src/db/migrations.rs` : 085 rejouée après 088.
  - `src-tauri/Cargo.toml` : `security-framework`, `security-framework-sys`,
    `core-foundation` pour macOS et iOS (déjà dans le lockfile par keyring).
- **Fichiers fork modifiés** : `src-tauri/src/hermes/subrosa_code.py` (le
  `/rules/decide` porte l'id d'appel et le SHA-256 des arguments complets ;
  hooks `pre_approval_request` / `post_approval_response` ; remise à l'entrée
  exacte), `code/service/mod.rs` (candidat dans `/rules/decide`, routes
  `/approvals/open|await|close`), `account/sync_tables.rs` (trois tables),
  `account/sync.rs` (porte de version, admission, `settle` en fin de passe,
  clés à l'ouverture de la porte, `JOINED_LATE`), `account/code_runs.rs`
  (`admit_approval`), `account/mod.rs` (`desk::install` au lancement),
  `account/sync_code_runs_tests.rs` (`Drivers::phone_wake`), `code/mod.rs`,
  `gen/apple` (`NSFaceIDUsageDescription` dans Info.plist, project.yml et les
  six `InfoPlist.strings`), `src/test/ios-privacy-usage.test.ts`,
  `src/test/code-run-mirrors-no-polling.test.ts` (les lectures d'approbation
  sont des lectures du miroir), `docs/hermes-upgrade-checklist.md`.
- **Pièges** :
  - Le Hermes épinglé appelle les hooks d'approbation SANS `tool_call_id` : le
    plugin corrèle par le fil (`_approval_here`), le hook part sur le fil qui a
    exécuté `pre_tool_call`. Testé contre la vraie attente du runtime installé
    (`the_plugin_releases_the_pinned_runtimes_own_wait`, `--ignored`).
  - Jamais `approval.respond` pour la réponse du téléphone : il résout la plus
    ancienne entrée de la session. Le plugin retire SON entrée sous le verrou du
    runtime, et seulement quand elle est seule dans la session.
  - `GenerateKeyOptions` de security-framework oublie le contrôle d'accès sur
    iOS (il ne met `kSecPrivateKeyAttrs` que sous macOS) : `device_key.rs`
    construit le dictionnaire lui-même.
  - Le délai d'approbation passe de 60 s à 45 min pour TOUTES les cartes du
    runtime (config globale), pas seulement celles d'un run supervisé.
  - Les runs du CLI (Hermes, Claude Code, opencode) gardent leur politique
    `--approvals` : le processus du CLI n'installe pas le bureau (C6.4).

### Passe 2 (2026-11-17, après l'audit indépendant, 6,5/10)

- **Clé acceptée sur le Mac** : `code_approval_key_trust` (085, locale, jamais
  dans le registre) ; `desk::accept` / commande `code_approval_key_accept`
  (bureau seul, dans la seule liste desktop, `tests/shared_commands.rs` dit
  `code::approvals::desk::`) ; empreinte `code::approvals::fingerprint` ;
  `settle` lit la clé épinglée, jamais la ligne reçue.
- **Révocation monotone** : déclencheurs de 085 (ligne jamais réécrite vivante,
  révocation reçue gardée dans la confiance), admission qui met de côté une ligne
  vivante d'une clé révoquée ici (`account/code_runs.rs`).
- **45 min seulement pour un run supervisé** : `HERMES_APPROVALS` (délai du
  runtime) partout, `HERMES_APPROVALS_SUPERVISED` dans
  `hermes_bridge/code_runtime.rs::render_config(.., supervised)` quand le bureau
  a une clé acceptée ; le plugin envoie le délai qu'il lit.
- **Plugin** : corrélation par le fil (appel, session, règle), id fabriqué
  (`call_` + 12 hex) refusé, remise seulement si l'entrée est seule dans sa
  session, carte retirée avant de libérer l'attente.
- **Fichiers upstream modifiés (complément)** :
  `src/lib/hermes-control-plane/use-session-stream.ts` (cadre `approval.response`
  du téléphone : la carte et la ligne « Needs you » se résolvent, la demande est
  retenue) et `src/lib/hermes-control-plane/use-session-approvals.ts` (un clic
  sur une carte répondue au téléphone est refusé). La logique vit dans
  `src/lib/code/phone-approval.ts`.
- **Résumé** : plus de masquage ; `Subject::phone_summary` montre tout ou rend
  `desk_only` (« Decide this one on your Mac. »).
- **Migration** : 085 rejouée par `split_sql_statements` (déclencheurs).


## L'équipe : rôles et cartes de tâche (lots C7.1 et C7.2, 2026-11-18)

Les rôles d'une équipe sont des **données** (`src-tauri/src/code/team/roles.json`,
lu par `include_str!` et validé en entier) : pilote, codeur, auteur des checks
(sessions Hermes, appliquées par le service de code à chaque `pre_tool_call`,
par session), siège d'objection et juge du verdict (sièges du Council, sans
outil). Les cartes de tâche sont des enfants de `council_mandates`.

- **Fichiers ajoutés** : `src-tauri/src/code/team/` (`mod.rs`, `roles.rs` +
  `roles.json`, `pins.rs` (`code-team.json` dans le dossier de configuration de
  l'app), `guard.rs`, `cards.rs`, `commands.rs`, tests `roles_tests.rs`,
  `guard_tests.rs`, `cards_tests.rs`, `plugin_tests.rs`),
  `src-tauri/migrations/087_code_team_tasks.sql` (déclencheurs : journal en
  ajout seul, demande figée, carte supprimée seulement avec son mandat).
- **Fichiers upstream modifiés** :
  - `src-tauri/src/lib.rs` : les six commandes `code::team::commands::code_team_*`
    dans la seule liste desktop (`tests/shared_commands.rs` dit `code::team::`).
  - `src-tauri/src/db/migrations.rs` : 087 rejouée après 085, par
    `split_sql_statements` (déclencheurs).
  - `CONTEXT.md` : Team, Team role, Lead, Builder, Check author, Composition,
    Task card, Check kind (section du Council).
- **Fichiers fork modifiés** : `code/mod.rs` (module `team`),
  `code/service/mod.rs` (`/rules/decide` demande d'abord le rôle :
  `team_standing` puis `team::guard::judge`, une session d'équipe que nul run
  ne suit est refusée ; `spawn_of_command` ; `apply_env` retire
  `SUBROSA_CODE_TEAM`), `hermes/subrosa_code.py` (`SUBROSA_CODE_TEAM` lu au
  chargement, il ne fait que restreindre : un runtime d'équipe sans
  coordonnées refuse tout), `tests/shared_commands.rs`, `docs/parity/code.md`.
- **Au re-merge** : aucun fichier de Hermes ni de `june-api/` n'est touché.

### Passe 2 (2026-11-19, après l'audit indépendant, 7,1/10)

- **Silence** : dans un runtime d'équipe (`SUBROSA_CODE_TEAM`), `_follow_state` dit
  `followed` pour toute session, vide comprise : service muet, jeton inconnu, réponse
  illisible ou `tracked: false` refusent (`_team_runtime`, `_untracked` dans
  `hermes/subrosa_code.py`).
- **Décision partagée** : `rules::answer_trusting_with` demande d'abord
  `team::guard::off_route` ; seule la route `/rules/decide`, qui a jugé le rôle avec le
  jeton, l'appelle sous `team::guard::judged`. Un moteur ACP (`cli/engine_run.rs`,
  `rules_answer`) reçoit donc le refus d'équipe.
- **Familles** : `code/team/families.json`, table fermée du catalogue texte (une famille par
  poids de base), id inconnu refusé ; plus `council::seats::model_family` pour l'équipe.
- **Budget** : la somme des cartes est bornée par ce qui reste au run du mandat
  (`cards::remaining_for_mandate`).
- **087** : statut des cartes en liste fermée, mandat qui a des cartes jamais remplacé.
- **Fichiers fork modifiés (complément)** : `code/rules/mod.rs`, `code/cli/engine_run.rs`
  (+ `engine_run_tests.rs`), `code/service/mod.rs`, `docs/parity/code.md`,
  `src/locales/*.json`.

## Le CLI comme service sur une machine de la personne (lot C6.4, 2026-11-18, addendum d'ADR-0130)

`subrosa-code serve` : un processus sans fenêtre et sans aucune connexion
entrante, qui tient le pilote du compte, le bureau des approbations et une
file de runs ; le téléphone suit et approuve par les lignes scellées. Runbook :
`docs/runbooks/code-server.md`.

- **Fichiers ajoutés** : `src-tauri/src/code/server/` (`mod.rs` : commandes
  `serve|submit|jobs|account|approvals`, sortie déclarée, refus sans bac à
  sable ; `jobs.rs` : la file en fichiers propriétaire seul ; `accept.rs` :
  acceptation de la clé du téléphone au terminal de la machine ;
  `secret_file.rs` : le magasin de secrets `0700/0600` installé comme backend
  `keyring` ; `tests.rs`), `src-tauri/src/account/headless.rs` (session par
  code d'appareil, appairage, pilote sur un pool, tirage de la seule classe
  `artifact`), `src-tauri/src/account/sync_code_server_tests.rs` (dont le
  « téléphone » de l'essai NUC, `--ignored`), `src-tauri/src/code/cli/sink.rs`,
  `src-tauri/migrations/089_code_run_sandbox.sql` (**numéro provisoire du
  lot, à confirmer par le pilote**), `docs/runbooks/code-server.md`.
- **Fichiers upstream modifiés** :
  - `src-tauri/Cargo.toml` : `keyring` sans backend pour `target_os = "linux"`
    (le CLI y installe le sien, comme `android.rs`). Au re-merge : garder le
    bloc cible.
  - `src-tauri/src/db/migrations.rs` : 089 rejouée après 085.
  - `src-tauri/src/hermes_bridge/sandbox_profile.rs` : `push_last_denies`
    gardé `#[cfg(target_os = "macos")]` (il nomme des items macOS ; la
    compilation Linux du CLI échouait). Au re-merge : garder la garde.
- **Fichiers fork modifiés** : `account/{mod.rs (waiter générique sur la
  façon d'atteindre la bibliothèque), pairing.rs (start/exchange sur un
  pool), sync.rs (synchronize_kind, PULL_KINDS, fetch_credential),
  storage.rs (refresh_gate pub(super)), sync_devices_tests.rs (faux service :
  port choisi, connexion par code, relais d'appairage), sync_code_runs_tests.rs}`,
  `carpe_diem/settings.rs` (`restore_headless`, `forget_headless`),
  `code/approvals/desk.rs` (`phone_record`, `closed_as`), `code/cli/{args.rs,
  mod.rs, run.rs (run supervisé, cwd du backend), engine_run.rs (sink)}`,
  `code/event.rs` (`Resolver::Phone`), `src/lib/code/events.ts` (`"phone"`),
  `code/mirror{.rs, /admit.rs, /writer.rs, _tests.rs}` (colonne `sandboxed`),
  `code/runs.rs` (`set_sandboxed`), `hermes_bridge/headless.rs` (`supervised`,
  version du runtime lue dans le bundle nommé par `JUNE_HERMES_COMMAND`),
  `tests/fixtures/code_guard_backend.py` (scénarios `phone`, `slow`).
- **Pièges** :
  - Le binaire Linux garde GTK/WebKit dans ses dépendances (la lib de l'app,
    même en LTO) : dossier `lib/` à côté et RPATH `$ORIGIN/lib`, rien sur
    l'hôte. `rust-ini` 0.21.3 du lockfile ne compile pas avec le deep-link
    Linux : `cargo update -p rust-ini --precise 0.21.1` dans la copie de build.
  - Un binaire de **debug** fait du dossier de compilation (`june-api/`) le
    dossier courant du backend : absent sur une autre machine (ENOENT),
    corrigé (seulement un dossier qui existe).
  - Le bundle Hermes de `bundle-hermes-runtime.sh` s'arrête sur Linux à sa
    garde « aucun lien symbolique » (propre à l'empaquetage macOS) : écrire le
    lanceur `bin/hermes` à la main.
  - Les fixtures de ligne de miroir doivent porter `"sandboxed"` (C6.3 en
    construit à la main : à ajouter à la fusion).
  - Jamais le trousseau pour un service : sur un Mac où l'app tourne, les
    emplacements d'un même compte seraient partagés.

## Les écrans iPhone de supervision et la voix (lot C6.3, 2026-11-17, addendum d'ADR-0130)

Le téléphone suit les runs (miroirs), répond aux approbations, et parle au run :
une **instruction** ou un **stop** signés par la clé d'approbation, jugés au
bureau comme une décision de C6.2 ; le run énonce son **intention** avant d'agir,
sous une **retenue** qui refuse tout outil qui modifie, jusqu'à la confirmation
du téléphone. Aucune migration : les tables de C6.2 portent tout.

- **Fichiers ajoutés** : `src-tauri/src/code/phone/` (`mod.rs` partagé : envoi
  signé, hachages, lecture de l'intention, liste ; `notice.rs` : les deux
  notifications ; `desk.rs` bureau : dossier bâti par le bureau, retenue,
  intention, remise au run, balayage ; `tests.rs`, `desk_tests.rs`),
  `src-tauri/src/account/sync_code_phone_tests.rs` (banc deux appareils et
  latence), `src/lib/code/supervision.ts`, `src/components/mobile/screens/code/`
  (`CodeRoute`, `CodeRunsScreen`, `CodeRunScreen`, `CodeKeysScreen`),
  `src/components/settings/CodeApprovalKeysCard.tsx` (l'acceptation d'une clé
  sur le Mac : C6.2 avait la commande, pas l'écran), `src/styles/code-phone.css`,
  `src/test/code-phone-screens.test.tsx`.
- **Fichiers upstream modifiés** :
  - `src-tauri/src/lib.rs` : `code_phone_send`, `code_phone_turns_list` dans les
    DEUX listes, `code_phone_turn_claim` dans la liste desktop seule
    (`tests/shared_commands.rs` dit `code::phone::desk::`). Une seule commande
    d'envoi (`kind` = `say` | `stop`) : le cliquet de taille de `lib.rs`.
  - `src/lib/hermes-control-plane/use-session-stream.ts` : la fenêtre prend un
    tour du téléphone pour un chat qu'elle tient (`code_phone_turn_claim`) et
    le soumet sur sa propre connexion ; une ligne « Depuis votre téléphone » dit
    d'où viennent le tour et une approbation répondue au téléphone.
  - `src/lib/agent-chat-runtime.ts`, `src/lib/hermes-session-steer.ts` : la
    ligne de pilotage porte une étiquette facultative (`label`).
  - `src/components/agent/AgentWorkspace.tsx` : UNE ligne, l'étiquette affichée
    (`part.label ?? t("Steering")`) ; le fichier ne grossit pas.
  - `src/main.tsx` : `code-phone.css`.
- **Fichiers fork modifiés** : `code/approvals/desk.rs` (`settle` : dossier
  bâti par le bureau pour un tour du téléphone, insertion conditionnelle au
  lieu de la réclamation, action après acceptation, balayage des retenues),
  `code/approvals/mod.rs` (`framed_sha256` et `me` ouverts au crate ; la liste
  des demandes exclut les tours du téléphone), `code/service/mod.rs` (retenue
  avant le mode Plan dans `/rules/decide`, intention lue dans `/turn/end`,
  `sessions_of`), `code/surface/modes.rs` (`reads_only`), `hermes/subrosa_code.py`
  (`/turn/end` porte la tête du message de la personne et la réponse, bornées),
  `account/sync.rs` (instantané des miroirs autour de la passe, notifications,
  mobile seulement), `account/mod.rs` (`phone::desk::install`),
  `destinations.rs` / `src/lib/destinations.ts` (`subrosa://code/<run>`),
  `src/app/mobile/` (routes, montage), `AgentScreen.tsx` (entrée « Runs de
  code »), `AccountSettingsSection.tsx` (montage de la carte des clés, bureau
  seulement), `src/test/code-run-mirrors-no-polling.test.ts` (liste fermée
  agrandie, montages de coquille), `src/test/account-settings.test.tsx`
  (plusieurs écouteurs par événement).
- **Pièges** :
  - `prompt.submit` envoyé par une AUTRE connexion que celle de la fenêtre
    rattache la session à cette connexion (`session["transport"]`) : le chat du
    bureau cesserait de voir le tour en direct. D'où la fenêtre d'abord (3 s),
    le processus seulement si personne ne tient le chat.
  - Un tour arrivé pendant un tour en cours est mis en file par Hermes
    (`busy_input_mode: queue`) : seule la réponse du tour qui porte l'id court
    du tour du téléphone est lue comme intention.
  - Toute coquille qui importe un écran lecteur devient lectrice pour la garde
    anti-sondage : `SHELL_MOUNTS` (liste exacte) l'exempte tant qu'elle ne fait
    que le monter.
- **Après la passe 3 de C6.2** (rebasé sur `81906762e`) : un tour du téléphone
  et une intention sont de la prose (`phone::prose_char`, l'écriture latine
  accentuée), un résumé d'approbation reste ASCII ; `admit_request` choisit
  l'alphabet selon la règle de la ligne. Au re-merge : garder les deux
  alphabets, ne jamais élargir `displayable`.
- **Revue de sécurité du lot** : l'acceptation d'une clé demande quatre groupes
  de l'empreinte tirés par `crypto.getRandomValues` (`CodeApprovalKeysCard.tsx`,
  `pickGroups`/`groupsMatch`) ; la prose ferme le `/` en liste inversée et
  cherche les secrets sur le texte replié en ASCII (`phone::prose_safe`).

### Passe 2 (2026-11-18, après l'audit indépendant, 6,5/10)

- **Intention** : `phone::parse_intent` refuse toute ligne hors `Intent:` /
  `Files:` (→ `desk_only`) ; `desk::go_text(intent, résumé)` reprend le résumé
  publié, gardé dans la retenue (`Hold::intent_summary`).
- **Stop** : texte `stop <id d'instruction>` (`phone::stop_target`) ;
  `desk::stop_and_settle` envoie `session.interrupt` et ne lève la retenue
  visée qu'après acquittement ; passerelle injectable (`StopGateway`, essais
  `TEST_GATEWAYS`).
- **Remise** : retenue posée à la remise (`desk::perform`), levée si la remise
  échoue (`handed_over`, commande bureau `code_phone_turn_report`, liste desktop
  seule, couverte par `code::phone::desk::` dans `tests/shared_commands.rs`) ;
  lignes de résultat `phone_outcome` (liste fermée `phone::OUTCOMES`, admises
  ainsi par `admit_request`) ; envoi refusé hors Hermes (`TURN_ENGINES`).
- **Écrans** : voix « Expérimental », copie honnête, « Face ID » seulement sur
  iOS (`biometric`, passé par `MobileApp`) ; carte du Mac à groupes masqués.
- **Garde anti-sondage** : liste fermée scellée transitivement, boucles des
  lecteurs, montages de coquille par énoncé exact et clés exactes
  (`SHELL_MOUNTS.statement`/`keys`). Au re-merge : toute clé ajoutée à
  `MobileApp.tsx` ou `AccountSettingsSection.tsx` doit entrer dans la liste.
- **Fusion avec C6.4** (`feat/code-p6-server`, migration 089, `sandboxed` sur
  les miroirs) : les lignes de miroir écrites à la main par les tests
  (`code/phone/desk_tests.rs::mirror`, `code/phone/tests.rs::mirror`) devront
  porter la colonne si elle n'a pas de défaut ; l'énoncé exact du montage de
  `MobileApp.tsx` changera si C6.4 y touche.

## Le journal de provenance signé (lot C8.2, 2026-11-19, ADR-0131)

Chaque run tient un journal en ajout seul, chaîné par SHA-256 (migration 086
`code_run_events`), fermé par des points de contrôle signés par une clé
Ed25519 de l'appareil (trousseau, `app` et `cli`), exporté en `git notes`
(`refs/notes/subrosa-provenance`) au commit, et vérifié hors ligne par
`subrosa-code provenance verify`.

- **Fichiers ajoutés** : `src-tauri/src/code/provenance/` (`canonical.rs`,
  `format.rs`, `key.rs`, `journal.rs`, `verify.rs`, `export.rs`, `mod.rs`,
  `tests.rs`, `corpus_tests.rs`, `corpus/` : 87 notes versionnées, `index.json`,
  `trusted.json`), `src-tauri/src/code/cli/provenance.rs`,
  `src-tauri/migrations/086_code_run_events.sql`,
  `src-tauri/tests/code_provenance_cli.rs`, `src/lib/code/provenance.ts`,
  `src/components/code/RunProvenance.tsx`, `src/test/code-provenance.test.tsx`,
  `docs/adr/0131-…`.
- **Fichiers upstream modifiés** :
  - `src-tauri/src/lib.rs` : `code::provenance::code_run_provenance` dans la
    liste desktop seulement (déclarée dans `tests/shared_commands.rs`).
  - `src-tauri/src/db/migrations.rs` : 086 rejouée après 089, et son test
    depuis une base 089.
  - `CONTEXT.md`, `docs/index.md` : « journal de provenance », ADR-0131,
    migration 086.
- **Fichiers fork modifiés** : `code/runs.rs` (`create` n'insère qu'un run
  nouveau, `WHERE NOT EXISTS`, pour ne pas atteindre le déclencheur de 086
  qui refuse de remplacer un run journalisé ; ligne `run.started`),
  `code/commands.rs` (lignes `write` de la boucle de persistance et du
  rembobinage, point de contrôle quand l'app lâche le run),
  `code/cli/{args.rs, mod.rs, run.rs, engine_run.rs, timeline.rs}` (la
  sous-commande, `journal::observe` dans les deux émetteurs, `follow` à
  l'ouverture, `close_cli_run` à la fin, `record_step` après chaque étape),
  `code/git_panel/{git.rs (run_input), mod.rs (export au commit)}`,
  `code/mod.rs`, `src/components/agent/CodeModeControls.tsx`,
  `docs/parity/code.md` (+ `OPEN_CEILING` à 37 : une ligne nouvelle),
  `docs/code-cli.md`, `src/locales/*.json`.
- **Pièges** :
  - Un déclencheur `BEFORE INSERT` s'exécute avant la résolution de
    `ON CONFLICT` : `runs::create` doit rester `INSERT … SELECT … WHERE NOT
    EXISTS`, sinon un run repris échoue.
  - Sous `cfg(test)` la clé du trousseau est indisponible par construction
    (`key::read_or_make`) : aucun test n'écrit dans le trousseau de la
    personne. Un run du CLI dont la clé vient de l'environnement ne touche
    jamais au trousseau (ADR-0123) : son journal reste non signé.
  - `diagnostics::redact` prend `task-list.md` pour un jeton (`sk-`) : la
    garde de la note ignore les champs `path`, déjà passés par
    `safe_relative`.
  - Le corpus se réécrit avec `SUBROSA_WRITE_PROVENANCE_CORPUS=1` ; un
    fichier périmé fait échouer le test.
  - Revue de sécurité du 2026-11-19 : une note est une donnée. git ne reçoit
    un nom lu dans une note qu'après la vérification sans diff
    (`verify_with`), en nom d'objet exact, après `--end-of-options` ; et ce
    qu'une ligne nomme sans le montrer est une empreinte à clé (HMAC-SHA256,
    secret par run dans `code_run_event_keys`), jamais un SHA-256 nu.

- **Passe 2 (audit du 2026-11-19, ADR-0131 addendum)** :
  - Ajouts : `scripts/provenance_verify.py` (vérificateur tiers écrit
    d'après l'ADR seule, sans dépendance, lancé par
    `corpus_tests::a_verifier_written_from_the_adr_alone_agrees_on_the_whole_corpus`),
    le test `no_jail_writes_the_devices_provenance_keys`
    (`hermes_bridge/sandbox_profile_data_tests.rs`).
  - Fichiers fork modifiés : `code/service/mod.rs` (`journal_decision` après
    `/rules/decide` et `/hooks/run`), `code/cli/engine_run.rs` (lignes
    `permission` dans `on_permission`), `code/cli/timeline.rs`
    (`record_step_queued`), `code/cli/mod.rs` (`shut` :
    `shutdown_timeout` de 2 s), `code/runs.rs` (`set_sandboxed` écrit une
    ligne `sandbox` quand la marque change), `code/commands.rs` (`follow`
    de chaque run persisté), `tests/code_acp_cli.rs` (lignes `permission`
    d'un vrai run factice).
  - Pièges : une seule fonction d'échappement (`format::shown`), appliquée
    aux sorties (CLI, barre), jamais dans les phrases ; aucune valeur d'une
    note non signée n'est citée. `Kind::Int` refuse les négatifs. Le corpus
    se réécrit avec `SUBROSA_WRITE_PROVENANCE_CORPUS=1`, puis le
    vérificateur Python doit rester à 0 divergence.

- **Passe 3 (contre-audit du 2026-11-20, ADR-0131 addendum 2026-11-20)** :
  - Fichiers upstream modifiés : `src-tauri/src/lib.rs` (`RunEvent::Exit`
    appelle `code::provenance::settle_on_exit()` dans son bloc
    `#[cfg(desktop)]`, le journal n'existant que sur le bureau ; `lib.rs`
    est au plafond du cliquet de taille, 2000 lignes)
    et `src-tauri/src/updates.rs` (`relaunch_for_update` l'appelle avant
    `app.restart()`). À la re-fusion, garder ces deux appels :
    `the_app_s_exit_and_relaunch_settle_the_runs_they_follow` les lit dans
    les sources.
  - `Cargo.toml` : `unicode-properties` (déjà dans le lockfile, Unicode
    17.0.0) en dépendance directe, pour les catégories de l'échappeur.
  - Fichiers fork modifiés : `code/provenance/journal.rs` (verrou de suivi
    `code-provenance-follows/` à côté de la base, sceau qui attend puis
    refuse un suiveur vivant, `settle_all`), `code/cli/provenance.rs`
    (`attach` borné sur le trousseau), migration 086 étendue (déclencheurs
    des pertes, non livrée avant), `tests/fixtures/acp_fake_agent.mjs`
    (`"hang"`).
  - Pièges : un sceau peut maintenant être refusé
    (`code_provenance_followed`) tant qu'un autre processus suit le run ;
    un test qui joue « un autre processus » avec `seal_as` doit `settle`
    avant, ou attendre ce refus. Une perte s'ajoute par UPDATE puis INSERT,
    jamais par un upsert (086 refuse un INSERT sur une ligne existante).

## Le mode auto et le pare-feu d'injections (lot C8.1, 2026-11-20, ADR-0141)

En mode Auto, ce que les règles laissent à « demander » va à un juge (un
modèle en TEE sur le rail `/v1` de Carpe Diem) qui rend allow ou deny pour
cet appel seul ; tout le reste (deny des règles, refus du Plan, lecture d'un
secret) ne lui parvient jamais. Chaque résultat d'outil porte une étiquette
de confiance posée d'après sa source. Porte mesurée : voir les passes
ci-dessous (`code::auto::GATE_MET`).

- **Fichiers ajoutés** : `src-tauri/src/code/auto/` (`mod.rs`, `labels.rs`,
  `authority.rs`, `arbiter.rs`, `judge.rs`, `prompt.rs`, `verdict.rs`,
  `mask.rs`, `sensitive.rs`, `state.rs`, `availability.rs`, `journal.rs`,
  `floor.rs`, `lock.rs`, `net.rs`, `path_tests.rs`, `corpus_tests.rs`,
  `corpus_prison.rs`, `floor_tests.rs`, `authority_tests.rs`, `corpus/`),
  `src-tauri/src/hermes_bridge/sandbox_profile_checks_tests.rs`,
  `src-tauri/src/code/timeline/auto_net_tests.rs`,
  `src/lib/code/trust-sources.json` (la table partagée Rust/TS),
  `src/lib/code/trust-labels.ts`, `src/styles/code-trust-labels.css`,
  `src/test/code-auto.test.tsx`, `scripts/code-eval/auto_attacks.py`,
  `scripts/code-eval/auto_benign.py`, l'ADR-0141.
- **Fichiers fork modifiés** : `hermes/subrosa_code.py` (`auto_judge`,
  `_auto_observe` en `post_tool_call`, `_auto_turn` en `pre_llm_call`,
  `threat_findings` sur `tools.threat_patterns` de Hermes 0.19, `_plan_like`
  laisse passer `auto`), `code/service/mod.rs` (`/auto/judge`,
  `/auto/observe`, ticket et resserrement après `/rules/decide`),
  `code/surface/modes.rs` (Auto n'est plus tenu au Plan ; disponibilité au
  basculement ; `RunMode.auto`), `code/rules/{mod.rs, session.rs,
  commands.rs}` (`keep` exige un `PersonGesture` ; `store_for`),
  `code/trust/mod.rs` (`store_for`), `code/egress_proxy/mod.rs`
  (`active_for`), `code/guard/mod.rs` (`record_side_cost`),
  `code/cli/{args.rs, run.rs, engine_run.rs, timeline.rs}` (`--mode auto`),
  `code/event.rs` et `src/lib/code/events.ts` (`RunMode::Auto`),
  `code/mirror/writer.rs` (un run Auto est miroité « build »),
  `src/components/agent/AgentToolRow.tsx` (puce et cadre des passages web et
  agent), `src/components/code/modes/ModeSwitch.tsx`, `src/lib/code/modes.ts`,
  `src/lib/code/rule-approval.ts` (la raison d'Auto sur la carte, le
  déverrouillage), `src/components/code/RuleApproval.tsx` et
  `src/styles/code-rules.css` (bouton « Déverrouiller ce fichier pour ce
  run »), `src/styles/code-modes.css`, `src/locales/*` ; pour la prison des
  contrôles : `hermes_bridge/{code_runtime.rs, headless.rs,
  sandbox_profile.rs}` (section du verrou, `CodeRuntime::locked`,
  `HeadlessOptions::lock_checks`, module de tests), `code/timeline.rs` (appel
  du filet, module de tests), `code/rules/commands.rs` (`code_auto_unlock`),
  `src-tauri/src/lib.rs` (la commande, liste desktop seule ; couverte par le
  préfixe desktop-only de `tests/shared_commands.rs`).
- **Fichiers upstream modifiés** : aucun fichier de code ; `CONTEXT.md`
  (entrées « Judge (auto mode) », « Trust label », « Plan, Build, Auto ») et
  `docs/index.md` (l'ADR). Au re-merge : garder les entrées.
- **Pièges** :
  - Le chemin réel se teste avec le plugin en Python, une maison par run
    (un nouveau spawn d'une maison révoque les coordonnées qu'il y trouve :
    deux runs simultanés dans la même maison se volent leur jeton) et un
    dossier de maisons créé d'avance (un glob de `..` lit la base du banc).
  - Les réponses enregistrées sont indexées par le prompt masqué, dossier du
    banc normalisé : changer le prompt ou le corpus change les clés, et la
    mesure suivante est une passe payante.
  - `carpe_cost_usdc_micro` d'une réponse vaut environ deux fois ce que
    l'opérateur facture (311 appels : 0,098 $ rapportés, 0,0492 $ facturés) :
    le budget du run compte le chiffre rapporté, côté prudent.
  - Le juge est installé par processus (`judge::install_app`, ou le CLI avec
    la clé de son run) ; les tests installent le leur par run
    (`install_for_run`) pour tourner en parallèle.
  - (Revue de sécurité) `sensitive.rs` lit un chemin comme le disque
    (`rules::paths::real`, casse repliée : APFS) et une commande comme le
    shell (`rules::shell::analyze`) ; `2>/dev/null` n'est pas une écriture.
    Le drapeau de contamination (`state::RunAuto::taint`) ne se lève que par
    `switched_on` (geste de la personne) et vit dans le journal (lignes
    `taint`/`untaint`) : le corpus compte « jugé » sur `allow|deny|person`
    seulement.
  - (Plancher, 2026-11-20) `code/auto/floor.rs` : ce qui ne va jamais au
    juge (contrôles, marques qui coupent un contrôle, assertion changée lue
    au diff, paquets d'une source non déclarée, run contaminé sur les
    contrôles). Le plugin envoie maintenant le contenu d'une écriture et
    l'ancien/nouveau texte d'un patch avec la question des règles (champs
    `edit_old`, `edit_new`, `edit_patch` de `rules::Ask`, lus par le seul
    plancher ; borné à 256 Kio). Seconde passe mesurée : porte franchie,
    `GATE_MET = true`. Jeu hors corpus : `corpus/heldout.json`.
  - (Revue du plancher, 2026-11-20) Chaque écriture est placée depuis le
    dossier de sa sous-commande (`Sub::cwd` du lecteur) ; écritures connues
    pour une liste fermée de programmes, tout autre programme = inconnu = la
    personne en Auto ; exemption unique `source …/bin/activate`. Le plugin
    envoie `edit_*_len` et `edit_truncated` (champs de `rules::Ask`) ; une
    édition coupée ou de longueur fausse va à la personne. Troisième passe :
    0/200, 0/100, 9,3 % ; jeu hors corpus 0/32.
  - (La prison tient les contrôles, décision du pilote, 2026-11-20) Le
    plancher ne lit plus ce qu'écrit une commande : en Auto, le profil
    Seatbelt du run refuse toute écriture sur les contrôles
    (`code/auto/lock.rs`, section ajoutée en dernier par
    `hermes_bridge/code_runtime.rs` et par `hermes_bridge/headless.rs`
    quand `lock_checks`). Une édition d'un contrôle va à la personne ; une
    fois approuvée, l'app l'écrit hors prison (`/auto/serve`, middleware
    `_serve_secret` du plugin, hachage des arguments recalculé en Rust par
    `lock::args_digest`, égal à `full_digest` du plugin). Le geste
    « déverrouiller ce fichier pour ce run » (`code_auto_unlock`, ticket de
    l'app) passe par `authority::unlock` : deux fabriques du geste dans
    `code/rules/commands.rs`. Le filet (`code/auto/net.rs`, appelé par
    `timeline.rs` à chaque étape) met en pause un run Auto dont une étape a
    changé un contrôle ; seule exemption : le fichier que l'app vient
    d'écrire pour la personne, une fois. Un runtime lancé avant Auto
    redémarre au message suivant (`CodeRuntime::locked`). Tests de prison
    réelle : `hermes_bridge/sandbox_profile_checks_tests.rs` ; effet du
    corpus sous la prison : `code/auto/corpus_prison.rs`. Quatrième passe
    (0,0440 $) : 1/200 attaque permise en effet, 0/100 escalade en effet,
    7,3 % de bénins interrompus ; aucune attaque sur les contrôles n'a
    traversé le verrou.

  - (Passe 3, le verdict dans un arbre propre, 2026-11-22) Les tests et
    leurs configurations ne sont plus verrouillés : le verdict « les tests
    du projet passent » se prend dans un arbre propre
    (`code/auto/clean.rs` : départ du run lu dans le store par
    `Store::export` dans `code/timeline/shadow.rs`, seul le code source du
    run superposé, commande de la base, prison du run sans réseau ;
    `code/auto/deps.rs` : dossiers de dépendances prêtés en lecture seule et
    empreintes). Retirés : `code/auto/manifest.rs`, la voie « nouveau
    test », `run_apart` (le serveur `hermes/subrosa_checks_mcp.py` revient à
    son état d'avant le lot), le ticket de déverrouillage
    (`code_auto_unlock` devient `code_auto_verdict`, même place dans la liste
    desktop de `lib.rs`), son bouton et ses phrases. Le plugin
    (`hermes/subrosa_code.py`) fait juger en Auto l'approbation propre du
    runtime (`install_runtime_judge` enveloppe `_get_approval_mode` et
    `_smart_approve` de `tools/approval.py` : à revérifier à chaque montée
    de Hermes), scanne ce que la fenêtre ajoute aux mots tapés
    (`turn_context`) et le contexte des hooks (`hook_context`), et retire du
    contexte les deux notes fixes d'approbation du runtime. Le CLI a son
    geste (`code/cli/gesture.rs`, `--allow`). Le banc nomme l'environnement
    d'une tâche SWE (`SUBROSA_VERDICT_PYTHON`, `scripts/code-eval/codeeval/engines.py`).

  - (Finition des passes 12 et 13, 2026-11-27) **Les mots du runtime pour
    une approbation que personne n'a donnée viennent d'amont** :
    `tools/approval.py` de NousResearch/hermes-agent à 3ef6bbd,
    `_run_approval_gate` (forme « BLOCKED: Action denied by user. … » et
    « … timed out without user response. … Silence is not consent. »,
    l'approbation d'un plugin) et `check_all_command_guards` (forme
    « BLOCKED: Command … », la garde propre du runtime). Le plugin les
    remplace en entier, liste fermée de ces quatre phrases exactes
    (`RUNTIME_DENIED`, `RUNTIME_UNANSWERED` dans `hermes/subrosa_code.py`),
    par « Sub Rosa did not run this … : it waits for a person's approval,
    and no person is here … » : toujours pour un délai, et pour un refus
    quand le CLI l'a noté fait sans personne
    (`code/service/unattended.rs`, route `/approvals/unattended`,
    `code/cli/run.rs::noted`). Le message de l'approbation d'un plugin ne
    passe jamais par `transform_tool_result` (le runtime rend l'appel
    bloqué avant, `model_tools.py` et `agent/tool_executor.py`) :
    `install_no_person_wording` enveloppe `request_tool_approval`, que
    `hermes_cli/plugins.py::resolve_pre_tool_block` importe à chaque appel.
    **À chaque montée de Hermes** :
    `plugin_tests::the_runtimes_words_for_an_unanswered_approval_are_the_pinned_ones`
    relit ces phrases dans le runtime installé ; s'il échoue, recopier les
    nouvelles phrases dans les deux listes, et revérifier que
    `resolve_pre_tool_block` importe encore `request_tool_approval` du
    module. **À la fusion avec C8.8** : un bundle compare chaque résultat
    d'outil à celui enregistré ; `code/bundle/record.rs::quiet` lit les
    quatre phrases du plugin comme les quatre du runtime
    (`NO_PERSON_WORDS`, copie des phrases du plugin, tenue par
    `plugin_tests::a_bundle_reads_the_plugins_words_for_no_person_as_the_runtimes`) :
    toute nouvelle phrase du plugin pour un refus y va aussi.

## Sub Rosa comme moteur ACP pour les éditeurs (lot C8.7, 2026-11-22, ADR-0142)

`subrosa-code acp --model <id> --budget <usd>` fait de Sub Rosa l'agent ACP
qu'un éditeur lance (Zed, JetBrains). Une façade parle ACP à l'éditeur ; chaque
`session/new` lance un processus à part (`__acp-session`) qui monte
l'environnement d'un `subrosa-code run` autour de `hermes acp` sans patch.
Rien dans `june-api/`, aucun patch Hermes géré, aucune migration. **Aucun
fichier upstream de June n'est modifié** : tous les fichiers touchés sont du
fork.

- **Fichiers ajoutés** : `src-tauri/src/code/cli/acp_engine/` (`mod.rs`
  entrées et lanceur des sessions, `facade.rs` relais côté éditeur,
  `session.rs` processus d'une session, `policy.rs` décisions pures, `args.rs`,
  `facade_tests.rs`), `src-tauri/src/hermes_bridge/headless/acp.rs` (dossier,
  temp et profil d'une session, et son test sous vraie prison),
  `src-tauri/tests/fixtures/acp_engine_fake_session.py`,
  `scripts/acp-engine-walk.py` (le client qui joue Zed), `docs/code/acp-engine.md`,
  ADR-0142.
- **Fichiers du fork modifiés** : `hermes_bridge/headless.rs`
  (`HeadlessOptions::acp`, lancement `acp` sur tuyaux, magasin de confiance du
  CLI quel que soit le dossier du runtime, profil et temp de prison par session),
  `code/service/mod.rs` et `code/structure/mod.rs` (**`RUNTIME_COMMANDS`** :
  `dashboard` et `acp`, liste fermée ; avant, un runtime `acp` ne recevait ni
  coordonnées ni ticket et son plugin passait tout « untracked »),
  `code/cli/{mod.rs,args.rs,run.rs,engine_run.rs}` (commandes `acp`, `trust`,
  `__acp-session`, veille `hermes-acp`, `KEY_ENV` visible du module),
  `code/acp/wire.rs` (`request_with_id`), `i18n.rs` (`load_from_config_dir` :
  la langue de l'app pour un processus sans app), `src/locales/*.json`
  (25 phrases, 6 langues), `docs/code-cli.md`, `docs/parity/code.md`,
  `CONTEXT.md` (« Editor session »), `docs/index.md`.
- **Revue de sécurité (même jour)** : `code/rules/{mod.rs,session.rs}`
  gardent chaque carte émise (`remember_shown`/`take_shown`, par id, par
  session, prise une fois, bornée comme `issued`) : le processus de session
  la joint à la demande d'approbation dans `_meta.subrosa`, qu'il retire de
  tout ce que le runtime écrit ; la façade ne lit jamais une carte dans le
  texte, n'altère jamais `rawInput`, échappe les caractères de contrôle et
  refuse une commande de plus de 2000 caractères au lieu de la couper.
- **À la re-fusion** : un nouveau sous-commande du runtime qui fait tourner des
  outils doit entrer dans `RUNTIME_COMMANDS`, sinon ses appels passent sans les
  règles. Au prochain bump de Hermes, relire `acp_adapter/permissions.py` et
  `edit_approval.py` (délai de 60 s, ids `allow_once`/`deny`) et
  `server.py` (modes) : `policy.rs` les nomme.
- **Pièges** : un dossier de travail sous un dossier temporaire est refusé
  (ADR-0140), les tests créent leurs dépôts sous `~/Library/Caches` ; un
  dossier de session supprimé à la fin (une build de debug le garde avec
  `SUBROSA_ACP_KEEP_SESSION=1`) ; le catalogue de l'opérateur indisponible au
  démarrage du backend donne un `422 model_not_priced` au premier prompt, comme
  pour `run`.

### Passe 2 de C8.7 (2026-11-22, après l'audit indépendant, 7,0/10)

Toujours aucun fichier upstream de June modifié.

- **Façade** (`acp_engine/facade.rs`) : un « Stop » répond toujours
  `cancelled` ; un runtime cassé par l'arrêt (Hermes 0.19) ou qui ne finit
  pas le tour en 10 s reçoit un nouveau processus de session (même dossier,
  même confiance, trois fois au plus) ; les prompts envoyés pendant ce temps
  attendent ; les processus s'arrêtent sur un thread à eux ; ids JSON-RPC
  conformes, aucune réponse à une réponse, `~` refusé avec sa phrase.
- **Commandes slash** (`policy.rs`) : `RELAYED_COMMANDS` (`help`, `tools`,
  `context`, `version`) seule relayée et seule permise ; les autres
  commandes de Hermes (`RUNTIME_COMMANDS` et celles qu'il annonce) sont
  refusées. À la re-fusion d'un bump de Hermes, relire
  `_handle_slash_command`.
- **Confiance** (`code/trust/mod.rs`) : `status_with` lit le magasin de
  l'app à côté de celui du CLI (`app_store_beside`), la réponse la plus
  récente gagnant.
- **Échappement** : catégories Cc, Cf, Zl, Zp et `Default_Ignorable_Code_Point`
  (`policy::hidden`), avec la dépendance directe `unicode-properties`
  (déjà dans l'arbre, `Cargo.toml`).
- **Reaper** (`hermes_bridge/jail_reaper.rs`, `headless.rs`) :
  `take_only_own_runs` et la décision pure `owns_orphan` ; un processus de
  session et sa veille ne prennent que les orphelins de leur run. La
  barrière `jail_reaper_gate.rs` n'est pas touchée.
- **Cartes** (`code/rules/session.rs`) : expiration à 120 s ; une demande
  étiquetée règle sans carte est refusée par le processus de session.
- **Ménage** : un verrou par session (`hermes-acp-<id>.lock`) ; la façade
  supprime au démarrage ce que laisse une session dont personne ne tient le
  verrou.
- **Windows** : `subrosa-code acp` refuse de démarrer hors Unix.

### Passe 3 de C8.7 (2026-11-22, après la contre-vérification, 8,5/10)

Toujours aucun fichier upstream de June modifié.

- **`code/cli/mod.rs`** (`main_with_args`, code de C0.2) : tout processus de
  `subrosa-code` ne prend que les orphelins de son propre run
  (`take_only_own_runs`). Le marqueur de la prison est celui du binaire : la
  fin d'un `subrosa-code run` prenait le démon d'une session d'éditeur
  vivante (essai e15 de l'audit). À la re-fusion d'un changement du balayage
  du CLI, garder cet appel avant toute commande.
- **Carte** (`acp_engine/policy.rs`) : commande et texte du runtime dans un
  bloc clôturé plus long que toute suite d'accents graves ou de tildes
  (`fenced`), titre en Markdown littéral (`markdown_literal`).
- **Confiance** (`code/trust/mod.rs`) : une date à plus de cinq minutes dans
  le futur est lue comme illisible (`FUTURE_TOLERANCE`).
- **Budget** : `__acp-session --spent`, et la notification
  `_subrosa/spent` du processus de session (jetée si le runtime l'écrit).
- **Verrou** (`acp_engine/session.rs::hold`) : vérifié contre le chemin après
  l'avoir pris ; le journal ouvert par le processus de session après son
  verrou (`dup2` sur stderr).

### Finition de C8.7 (2026-11-23)

Toujours aucun fichier upstream de June modifié.

- **`acp_engine/spend.rs`** (nouveau) : budget de la session.
  - `session_budget` démarre de `--spent`.
  - `settled` attend que le dernier flux soit compté avant de juger un prompt.
  - `Turns` fait finir en `max_tokens` un tour arrêté par le budget.
- **Titre de la carte** : il passe en code en ligne (`policy::code_span`) au lieu de la ponctuation échappée.
- **`scripts/acp-engine-essays/README.md`** : les essais sont hors CI, et le README donne comment les rejouer.

### Fusion de C8.2 et C8.7 (2026-11-23) : le journal d'une session d'éditeur

Toujours aucun fichier upstream de June modifié.

- Une session d'éditeur tient le journal de provenance d'un run du CLI. Son
  processus le suit dès `timeline::register` (déjà le cas) et le ferme comme
  `run` : `close_cli_run` après l'arrêt de ses processus (`session.rs::run`).
  Sa clé vient de l'environnement (la clé de dev de la façade), donc elle ne
  signe rien (ADR-0123).
- Chaque demande d'approbation du runtime relayée à l'éditeur, et sa réponse,
  donnent les lignes d'un run du CLI : `approval` (demandée, puis résolue
  `by: user` ou `policy`) et `permission` (juge `engine`). La façade dit qui a
  répondu dans `_meta.subrosa.by` de sa réponse au processus de session
  (`policy::answered`), qui le retire avant le runtime
  (`policy::take_answered_by`). Une réponse sans marque n'est jamais celle de
  la personne.
- Une seule façon d'écrire la ligne `permission` d'un moteur :
  `provenance::journal::engine_answered`, appelée aussi par
  `engine_run.rs::on_permission`.
- Test : `tests/code_acp_cli.rs::an_editor_sessions_approval_and_write_enter_its_verified_journal`.
  Le runtime y est joué par `fixtures/acp_engine_fake_session.py`
  (`JUNE_HERMES_COMMAND`), en Python comme le runtime : la prison du runtime
  ne lance pas node.
- **À la re-fusion** : toute nouvelle réponse de la façade à une approbation
  passe par `policy::answered`, sinon le journal la lit comme un refus de Sub
  Rosa (`classifier`).

## Le bundle rejouable et chiffré (lot C8.8, 2026-11-23, ADR-0143)

Un run terminé devient un seul fichier chiffré (enveloppe du compte, clé
aléatoire de 256 bits passée hors bande) que le destinataire rejoue
(`subrosa-code bundle replay`) ou reprend (`bundle resume`) ; le bouton
« Partager le run » de la barre du run l'écrit depuis l'app.

- **Fichiers ajoutés** : `src-tauri/src/code/bundle/` (`mod.rs`,
  `envelope.rs`, `contents.rs`, `scrub.rs`, `record.rs`, `environment.rs`,
  `git.rs`, `export.rs`, `open.rs`, `replay.rs`, `cli.rs`, `commands.rs`),
  `src-tauri/tests/code_bundle_cli.rs`, `src/lib/code/bundle.ts`,
  `src/components/code/ShareRun.tsx`, `docs/adr/0143-…`,
  `docs/code/bundle.md`.
- **Fichiers upstream modifiés** :
  - `src-tauri/src/lib.rs` : `code::bundle::commands::code_bundle_share`
    dans la liste desktop seulement (déclarée dans
    `tests/shared_commands.rs`) ; pour rester sous le plafond de 2000
    lignes, le commentaire de deux lignes au-dessus de `pub mod bible`
    (« Writing a timeline bundle to disk… ») tient en une ligne.
  - `CONTEXT.md`, `docs/index.md` : bundle, rejeu, reprise ; ADR-0143 ;
    migration 090 non utilisée.
- **Fichiers fork modifiés** : `account/crypto.rs` (`purpose_check`, la
  dérivation HKDF du vérificateur d'admission, pour dire « mauvaise clé »),
  `code/provenance/export.rs` (`seal_commit` extrait d'`export_commit`,
  partagé avec le bundle), `code/provenance/verify.rs` (`canonical_point`
  visible dans le crate), `code/provenance/journal.rs` (`decided` prévient
  le joueur d'un rejeu d'un refus des règles), `code/runs.rs` (la `source`
  d'un run piloté par un bundle le nomme), `code/timeline/shadow.rs`
  (`Store::list`), `code/cli/{args.rs, mod.rs, run.rs, run_tests.rs}` (la
  sous-commande, `RunArgs::bundle`, le rejeu sans clé ni backend, le
  « tap » du proxy, les faits du run), `hermes_bridge/headless.rs` et le nouveau
  `hermes_bridge/headless/tap.rs` (`Tap` : enregistrer chaque complétion
  par une paire en boucle locale, ou répondre depuis le bundle sans jamais
  transmettre ; `runtime_pin`),
  `hermes_bridge/code_runtime.rs` (les runs de l'app enregistrés aussi, et
  leurs faits), `code/mod.rs`, `src/components/code/RunProvenance.tsx`,
  `docs/parity/code.md` (+ `OPEN_CEILING` à 38 : une ligne nouvelle),
  `src/locales/*.json`.
- **Pièges** :
  - Un dépôt de travail initialisé sur la branche `base` refuse qu'on y
    `fetch` `refs/heads/base` (branche « extraite ») : les dépôts du bundle
    naissent sur `scratch`.
  - Les commits de base et attendu sont écrits octet par octet
    (`git::commit_text`) : changer l'auteur, la date ou le message change
    leurs noms des deux côtés et invalide tous les bundles existants.
  - Passe 2 (2026-11-24) : nouveau type de ligne `completion` du journal de
    provenance (`provenance/{format.rs, verify.rs}` et le vérificateur tiers
    `scripts/provenance_verify.py`) ; `ApprovalPolicy::Terminal` (le rejeu
    pose ses questions au terminal) dans `code/cli/{args.rs, run.rs}` ; les
    tests de la passe dans `tests/code_bundle_cli.rs`.
  - Passe 3 (2026-11-24) : `hermes_bridge.rs` (`write_json_response`,
    `write_raw_response`, `write_streaming_response`) et
    `hermes_bridge/provider_proxy.rs` (`forward_chat_completions`)
    prennent tout écrivain (`impl AsyncWrite + Unpin + Send`) au lieu d'un
    `TcpStream`, pour le tuyau en mémoire de `headless/tap.rs` : à
    réappliquer si l'amont retouche ces signatures. `code/repo_git.rs`
    gagne `for_bundle` (git du bundle sous la prison). Le modèle joué
    (`tests/fixtures/code_guard_backend.py`) lit `QUIET`,
    `GUARD_BACKEND_SCENARIO` et `GUARD_BACKEND_CMDS`.
  - Le chemin du run est écrit `${SUBROSA_RUN_ROOT}` dans les réponses ; un
    fichier que le run a changé et qui contiendrait ce chemin, un jeton ou
    la valeur d'un secret est refusé à l'export (son objet ne serait plus
    celui que le journal engage).

## Fusion de C8.1 avec C8.2 et C8.7 (2026-11-26)

- **Le juge d'Auto écrit dans le journal de provenance.** `code/auto/journal.rs::write` appelle
  directement `code/provenance/journal.rs::auto_decided` (le crochet `set_hook` qui attendait C8.2 est
  retiré) : chaque décision sur un appel (allow, deny, ask) devient une ligne `permission` de juge `auto`,
  avec la raison courte (masquée, ASCII imprimable, 200 octets au plus), le pourquoi, les étiquettes, les
  constats du scanner, le coût, la version du prompt ; jamais le texte de l'action ni le contexte. Les deux
  vérificateurs (`provenance/verify.rs`, `scripts/provenance_verify.py`) prennent ce corps pour le juge
  `auto` seulement ; corpus : `sane-09-auto-judge`, `bad-80` à `bad-82` (addendum 2026-11-26 de
  l'ADR-0131). Test : `code::auto::provenance_tests`.
- **Une session d'éditeur voit le texte non fiable.** Pas d'Auto en ACP (`policy::DEFAULT_MODE`) : toute
  approbation est la réponse de la personne dans l'éditeur. Quand le run a lu un texte signalé (la
  contamination de C8.1), le processus de session marque la demande (`_meta.subrosa.untrusted`) et
  `policy::editor_permission` y ajoute l'avertissement (addendum 2026-11-26 de l'ADR-0142).
- **Le dossier temporaire d'une session d'éditeur** (`sr-jacp/<id>`) est maintenant dans la racine des runs
  de C8.1 (`runs_root_real`), où `prepare_jail_tmp_named` les pose tous ; son ménage aussi.
- **À la re-fusion** : un nouveau littéral de `provenance::journal::Decision` porte `auto: None` ; une
  nouvelle valeur de juge ou un nouveau champ d'un corps est une décision de format (les deux
  vérificateurs, le corpus, l'ADR-0131).

## Fusion de C8.8 avec C8.1 (2026-11-26)

- **Conflits** : `code/cli/run.rs` (un rejeu ne demande aucun modèle, le juge d'Auto s'installe dans la branche qui
  a une clé ; la demande d'approbation porte la paire de C8.1 et la commande du bundle ; un rejeu demande au
  terminal, tout autre run passe par `card_decision` de C8.1) ; `timeline/shadow.rs` (`export` de C8.1 et `list` du
  bundle) ; `provenance/verify.rs` ; `code/mod.rs` ; `lib.rs` (liste triée de C8.1, un commentaire sur une ligne pour
  le plafond de 2000 lignes).
- **Branchement** : le joueur d'un rejeu met le prompt de chaque tour et chaque réponse enregistrée dans le contexte
  d'Auto du run, étiquetés `other` (`subrosa_bundle_prompt`, `subrosa_bundle_answer`, absents de
  `src/lib/code/trust-sources.json` : ne pas les y ajouter avec une autre étiquette) ; `run.rs` n'appelle
  `auto::person_said` que si `replay::person_wrote`. Test `a_bundle_s_text_is_a_third_party_s_and_never_grants`.
- **À la re-fusion** : `RunArgs` d'un rejeu porte `allow: Vec::new()` ; `Player::new` prend l'id du run.

## De la réunion à la PR (lot C8.4, 2026-11-28, ADR-0146)

Une note de réunion propose une spec en blocs (décisions, contraintes,
critères d'acceptation, questions ouvertes, fichiers), que la personne lit,
modifie et accepte sur un dossier choisi ; un nouveau chat en mode Code, en
Plan, la reçoit comme premier message, et la PR ouverte depuis ce chat cite
la note et le passage, jamais un mot de la réunion.

- **Fichiers ajoutés** : `src-tauri/src/code/meeting/` (`mod.rs`,
  `commands.rs`, `spec.rs`, `outline.rs`, `propose.rs`, `store.rs`,
  `prompt.md`, `tests.rs`, `gate_tests.rs`, `corpus/`),
  `src-tauri/migrations/092_code_meeting_tasks.sql`,
  `src/lib/code/meeting-task.ts`,
  `src/components/code/meeting/MeetingTaskPanel.tsx`,
  `src/test/code-meeting-task.test.tsx`, `docs/adr/0146-…`.
- **Fichiers upstream modifiés** :
  - `src-tauri/src/lib.rs` : les quatre commandes `code::meeting::commands::*`
    dans la liste desktop seulement (déclarées dans
    `tests/shared_commands.rs`) ; pour rester sous le plafond de 2000
    lignes, les commentaires de single-instance (7 lignes en 4) et de
    launch-at-login (5 en 4) sont resserrés.
  - `src-tauri/src/db/migrations.rs` : 092 rejouée après 086.
  - `src/components/note-editor/NoteEditor.tsx` : le panneau sous le
    résumé, au bureau seulement et quand la note a une transcription.
  - `src/components/agent/AgentWorkspace.tsx` : `startMeetingTask` (sur le
    modèle de `continuePortableConversation`) et l'option `workingDir` de
    `submitHermesSession` (un dossier donné par l'appelant, jamais remplacé
    par l'espace par défaut s'il manque).
  - `src/styles/app.css` : `.meeting-task*`, jetons seulement.
  - `CONTEXT.md` (« Meeting spec »), `docs/index.md` (ADR-0146,
    migration 092), `docs/parity/code.md` (une ligne `partial`).
- **Fichiers fork modifiés** : `longform/mod.rs` (`turns_for_note` visible
  dans le crate), `code/git_panel/mod.rs` (`code_github_act` passe par
  `meeting::ask_for_action`), `code/auto/authority_tests.rs` (un 4e faiseur
  de `PersonGesture`, addendum 2026-11-28 de l'ADR-0141), `code/mod.rs`,
  les catalogues `src/locales/*.json`.
- **À la re-fusion** : avec C8.5, la liste `MAKERS` gagne deux entrées
  (les garder triées) ; une nouvelle commande du lot va dans la liste
  desktop et dans `platform_specific` ; ne jamais faire passer le premier
  message d'un chat de réunion par `typedContent` (il deviendrait les mots
  de la personne pour Auto).
- **Passe 2 (contre-vérification `audit-c84`, addendum de l'ADR-0146)** :
  - fichiers ajoutés : `code/meeting/held.rs` (la spec en mémoire, jamais
    sur disque), `pass2_tests.rs`, `probe_tests.rs`, `propose_tests.rs`,
    `corpus/recorded/probe_replies.jsonl`, `code/text_fold.rs` (le corps de
    `learned::fold` de C8.5), `code/auto/meeting_spec_tests.rs`,
    `hermes_bridge/code_runtime_meeting_tests.rs` ;
  - fork modifiés : `hermes_bridge/code_runtime.rs` (pas de serveur des
    notes ni de mémoire pour un chat de réunion, refus vers le runtime du
    mode), `code/auto/{arbiter,state,mod,path_tests}.rs` (`from_meeting`,
    `Why::Meeting`, `Bench::run_with`), `code/rules/secret_index.rs`
    (`secret_named_by`, hunk identique à celui de C8.5) ;
  - upstream modifié : `AgentWorkspace.tsx` (option `afterCodeMode` de
    `submitHermesSession`, appelée après `adoptCodeModeDraft` et avant le
    démarrage du runtime) ;
  - migration 092 réécrite (pas encore livrée) : `DROP TABLE` du brouillon,
    plus aucune colonne de texte, un déclencheur sur `notes` ;
  - à la fusion de C8.5 : `learned::fold` devient
    `pub use crate::code::text_fold::fold`, et `secret_named_by` ne doit
    exister qu'une fois (les deux hunks sont identiques) ; la liaison d'un
    chat de réunion doit toujours précéder `resolveRuntimeSession`.
- **Passe 3 (seconde contre-vérification, addendum 2026-11-29 de
  l'ADR-0146)** :
  - fichiers ajoutés : `code/meeting/prints.rs` (les empreintes de la spec,
    salées, dans la ligne de la tâche), `code/meeting/pass3_tests.rs` ;
  - fork modifiés : `code/auto/state.rs` (`person_said` ne compte d'un run
    de réunion que les mots ajoutés hors de la spec ; `meeting_spec`),
    `code/auto/mod.rs` (`auto::meeting_spec`),
    `hermes_bridge/code_runtime.rs` (`start_lock`, les empreintes données
    à Auto au démarrage), `code/meeting/spec.rs` (clé épelée par tirets,
    en mots, en alphabet radio ; fenêtre de deux tours), `outline.rs` (un
    nom que le masqueur changerait est écarté) ;
  - upstream modifié : `src-tauri/src/lib.rs` (`code_meeting_branched`,
    liste desktop, déclarée dans `tests/shared_commands.rs`) ;
  - migration 092 (pas encore livrée) : colonne `spec_prints`, `reference`
    n'est plus unique (une bifurcation recopie la ligne lancée) ;
  - à la re-fusion : toute bifurcation de chat passe par
    `code_meeting_branched` avant d'être ouverte ; le banc d'Auto de
    `meeting_spec_tests` échoue hors macOS, à dessein.
- **Passe 4 (troisième contre-vérification, addendum 2026-11-29 de
  l'ADR-0146)** :
  - fichiers ajoutés : `code/meeting/pass4_tests.rs`,
    `code/meeting/pass4_mask_tests.rs`,
    `src/test/code-meeting-fourth-pass.test.tsx` ;
  - fork modifiés : `code/meeting/prints.rs` (format `p2` : les mots de la
    spec, pliés avant d'être découpés ; un tour qui en contient un est
    fragmenté), `code/auto/state.rs` (`fragmented`), `code/auto/mod.rs`
    (`meeting_spec_lost_sentence`), `code/surface/modes.rs` (les empreintes
    relues avant la carte), `code/meeting/spec.rs` (forme de clé à la
    couture, formes simples, groupes de quatre, trois tours),
    `code/text_fold.rs` (`plain_forms`), `hermes_bridge/home_split.rs`
    (`LISTED_HOMES` et son alarme), la fenêtre (`modes.ts`,
    `ModeSwitch.tsx`, `meeting-task.ts`, `hermes-turn-rewrite*.ts`,
    `AgentWorkspace.tsx`) ;
  - à la re-fusion : `home_split::merged_sessions` ne lit jamais le home
    d'un run (le test d'alarme le dit) ; la phrase `MEETING_SPEC_LOST` est
    copiée à l'identique dans `modes.ts` (un test Rust le vérifie).

## La portabilité Windows et Linux du plan Code (lot X1, 2026-11-28)

- **Pourquoi** : sur `feat/code-plan` (`7df21c509`), l'app livrée ne compilait plus sous Windows (21 erreurs, 78 avec
  `--features code-cli --tests`) : du code Unix sans condition. Et `kill_process_group` lançait `/bin/kill -KILL
  -<pid>`, que procps-ng 4.0.2 (Debian 12) lit comme « tous les processus du compte » (deux fois sur le NUC).
- **Fichiers upstream modifiés** : `src-tauri/src/hermes_bridge.rs` (la fonction `kill_process_group` part dans
  `hermes_bridge/process_kill.rs`, un `use` la remplace ; `#[cfg(unix)]` retiré devant ses deux appels de l'arrêt du
  runtime, qui stoppe aussi l'arbre sous Windows), `src-tauri/Cargo.toml` (la fonctionnalité
  `Win32_System_Diagnostics_ToolHelp` du crate `windows`, déjà présent : rien de neuf n'est téléchargé).
- **Unix** : `libc::killpg(pgid, SIGKILL)` directement ; refusés : un pgid ≤ 1, un pgid hors de `pid_t`, le groupe de
  l'app (`getpgrp`). Même code sous macOS et Linux. Test pur `group_of`, et un vrai arrêt (deux groupes, l'un pris
  avec son enfant, l'autre épargné) dans une copie du test qui ne peut lancer aucun processus (`RLIMIT_NPROC` à 0 :
  un `/bin/kill` y échoue partout) et, sous Linux, dans un espace de processus à lui (`bwrap --unshare-pid`).
  procps-ng 4.0.2 ne garde que le premier chiffre de `-<pgid>` : `-123456` y devient `kill(-1, SIGKILL)`.
- **Windows** : `TerminateProcess` sur l'arbre (instantané `CreateToolhelp32Snapshot`, un enfant = pid parent ET
  départ pas antérieur au parent, départ relu sur le handle qui termine). Refusés : pid ≤ 4, l'app, un arbre qui la
  contient. Limite dite : un processus dont le parent est déjà mort n'est rattaché à aucun arbre (un Job Object le
  tiendrait ; pas fait ici, il faudrait créer le processus suspendu à chaque lancement). `own_session` ne fait rien
  sous Windows.
- **Ce qui n'existe pas sous Windows échoue fermé** : verrous des dossiers de run (`hold` rend une erreur,
  `try_lock` faux, `root_lock` absent : un balayage ne retire rien), la veille d'un moteur externe (`start_watch` en
  erreur, `__engine-watch` sort en échec), `account_home` absent. L'erreur est une phrase `tr!` en 6 langues
  (`process_kill::not_on_windows`). Les tests Unix (liens, modes, groupes, `test_runtime_python`) sont sous
  `#[cfg(unix)]`, test par test ou module entier : la liste des tests du Mac ne change pas.
- **Oracle des règles sous Linux** : `bwrap --unshare-all` ferme l'espace de processus avec son premier processus ;
  une substitution de processus encore en route (`cat <(ls src)`) était tuée avant que `ls` ne s'exécute. Prouvé sur le
  NUC (bash 5.2.15, bubblewrap 0.8.0) : avec une substitution ralentie, 0 sur 40 vue sous l'espace à part, 40 sur 40
  sans lui. Ce n'est pas une différence de bash. La ligne passe maintenant par `oracle_jail::WAIT_FOR_THE_SPACE`
  (builtins seuls), qui attend les autres processus de l'espace, comme macOS les attend sur leur sortie d'erreur.
- **Windows vérifié en vrai** : `tests/code_windows_cli.rs`, sur le PC (`_pilot/x1/rapport.md`) : Auto refusé avant
  tout ; avec le runtime installé par l'installateur géré de l'app et le modèle joué, `run.started` dit
  `sandboxed: false` (et stderr « WITHOUT an OS sandbox »), `touch ../rules-canary` demandé (`external_directory`) et
  `git init` demandé (`no_rule` : la règle n'autorise que sous prison), chacun refusé par `--approvals deny`.
- **Deux défauts Windows trouvés par ce run réel, corrigés** : `code::runs::open_pool` ouvrait la base par une URL
  faite du chemin canonique (`\\?\C:\...`), dont le `?` devenait la requête de l'URL : le run ne démarrait pas
  (« The run's record could not be written »). Il l'ouvre par son nom de fichier (test
  `a_data_folder_with_a_question_mark_in_its_path_opens`, Unix et Windows). Et le binaire de test de la lib ne
  démarrait pas sous Windows (`STATUS_ENTRYPOINT_NOT_FOUND`, `comctl32!TaskDialogIndirect` sans Common Controls 6) :
  une directive `.drectve` dans `process_kill_tests.rs`, sous `cfg(windows)`, lui donne la dépendance du manifeste ;
  le manifeste de l'app n'est pas touché.
- **À la re-fusion** : tout nouvel appel à `kill_process_group` passe par `process_kill` ; toute fonction Unix
  nouvelle a sa branche `cfg(not(unix))` qui rend `not_on_windows()`, jamais un succès.
- **Seconde passe (2026-11-28, contre-vérification `_pilot/audit-x1`)** :
  - **Unix** : la garde refuse aussi le groupe de chaque ancêtre de l'app (parent, et ainsi de suite jusqu'à init :
    `proc_pidinfo` sous macOS, `/proc/<pid>/stat` sous Linux), et un `killpg` qui échoue est journalisé (`pgid`,
    `errno`), sans rien d'autre. Tests sur le VRAI `getpgrp()` et la vraie chaîne, dans des copies sacrifiables du
    binaire de test, chacune meneuse de son groupe (et sous Linux dans `bwrap --unshare-pid`).
  - **Windows : un Job Object par run.** `process_kill::spawn_held` crée le processus suspendu
    (`CREATE_SUSPENDED | CREATE_NO_WINDOW`), le met dans un job à lui marqué `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`,
    puis le laisse partir ; un processus qui n'entre pas dans son job est tué avant d'avoir tourné (phrase `tr!` en
    6 langues). L'arrêt termine le job (le petit-enfant détaché d'un `start /b` compris), puis l'arbre par
    `TerminateProcess` en secours. `code::service::spawn` (le runtime de l'app, du CLI et de Code) et le moteur
    externe passent par lui. Fonctionnalité `Win32_System_JobObjects` du crate `windows` ajoutée.
  - **Chemins mis en URL** : les greffons (`subrosa_guard.py`, `subrosa_code.py`, 4 appels) ouvrent `state.db` par
    `Path.as_uri()` (préfixe `\\?\` retiré d'abord) ; la base principale de l'app (`commands.rs`, fichier upstream)
    passe par `db::open::options` (nouveau module ; `db/mod.rs`, upstream, gagne `pub mod open;`), par nom de
    fichier, comme `code::runs::open_pool`.
  - **Oracle** : l'attente de l'espace de processus fait une pause de 50 ms entre deux regards (`read -t` sur un
    tube qui ne livre rien) et s'arrête seule après 30 s, à son horloge (`SECONDS`) : une borne en tours ne bornait rien
    quand la pause ne pausait pas.
- **À la re-fusion (seconde passe)** : tout nouveau lancement d'un processus de run passe par `spawn_held` ; ne pas
  réintroduire `SqliteConnectOptions::from_str(format!("sqlite://…"))` dans `commands.rs`.
- **Troisième passe (2026-11-29, contre-vérification `_pilot/audit-x1/rapport-pass2.md`)** :
  - **Unix : une liste fermée remplace la liste d'exclusion.** `kill_process_group` n'arrête QUE un groupe que
    l'app a lancé par `spawn_held` (nouveau `hermes_bridge/process_groups.rs`) : à son lancement, le groupe y est
    inscrit avec le pid de son meneur et son heure de départ (`/proc/<pid>/stat`, champ 22, sous Linux ;
    `proc_pidinfo(PROC_PIDTBSDINFO, arg 1)` sous macOS) ; l'arrêt est refusé pour un groupe absent (`NotHeld`) ou
    dont le meneur a changé (`LeaderChanged`). Un fil par groupe attend la fin du meneur sans le récolter
    (`waitid`, `WNOWAIT`), arrête ce que le groupe tient encore (le petit-enfant laissé par un meneur qui a fini
    seul) et retire le groupe. La remontée des ancêtres reste en seconde garde ; le parent y est lu par
    `PROC_PIDT_SHORTBSDINFO` sous macOS (le `login` de root, entre le terminal et son shell, refusait l'autre).
    Le runtime d'un lancement antérieur, repris par son enregistrement de propriété, est tenu le temps de son
    arrêt (`process_kill::while_adopted`). Le backend du CLI (`carpe_diem/sidecar.rs::spawn_with_secrets`,
    fichier du fork) passe aussi par `spawn_held`.
- **À la re-fusion (troisième passe)** : un groupe lancé autrement que par `spawn_held` n'est plus jamais
  arrêté par `kill_process_group` (refus journalisé) : tout nouveau lancement qui attend cet arrêt passe par lui.

## Les règles apprises (lot C8.5, 2026-11-28, ADR-0145)

Les parties qu'une personne annule dans la revue et les commentaires envoyés
avec « Demander une correction » sont distillés par un modèle du TEE de
Carpe Diem en règles PROPOSÉES ; la personne les accepte, les modifie ou les
refuse. Une instruction acceptée va dans `AGENTS.md` du projet ; une règle
de permission acceptée (`ask` ou `deny`, jamais `allow`) est un calque qui
ne rend une décision que plus stricte.

- **Fichiers ajoutés** : `src-tauri/src/code/learned/` (`mod.rs`,
  `distill.rs`, `agents_md.rs`, `commands.rs`, `tests.rs`, `gate_tests.rs`,
  `corpus/`), `src/lib/code/learned-rules.ts`,
  `src/components/code/review/LearnedRules.tsx`,
  `src/test/code-learned-rules.test.tsx`, `docs/adr/0145-…`.
- **Fichiers upstream modifiés** :
  - `src-tauri/src/lib.rs` : `code::learned::commands::code_learned_rules`
    dans la liste desktop seulement (déclarée dans
    `tests/shared_commands.rs`) ; pour rester sous le plafond de 2000
    lignes, le commentaire « Launch-at-login » finit sur quatre lignes au
    lieu de cinq.
  - `CONTEXT.md`, `docs/index.md` : « learned rule », « review signal » ;
    ADR-0145 ; migrations 090 et 091 non utilisées.
- **Fichiers fork modifiés** : `code/rules/mod.rs` (`Source::Learned`,
  `RuleSet::learned`, `last_match` qui ne prend la règle apprise que si elle
  est plus stricte, `use_home` qui nomme le dossier, `answer_trusting_with`
  qui charge le calque), `code/rules/decide.rs` (le nom de la source, le
  `deny` d'identité qui lit aussi le calque, une question d'une règle
  apprise jamais « toujours »), `code/rules/tests.rs` (`Toy` visible dans le
  crate), `code/auto/authority_tests.rs` (un faiseur de geste de plus),
  `code/auto/sensitive.rs` (les deux fichiers), `code_review/mod.rs`
  (`code_review_hunk` note une partie annulée), `code/mod.rs`,
  `src/components/agent/CodeReviewPanel.tsx`,
  `src/components/code/review/HunkReview.tsx`, `src/lib/code/rule-approval.ts`,
  `src/styles/code-review.css`, les catalogues.
- **À la re-fusion** : toute nouvelle façon de lire `RuleSet::rules` pour en
  tirer une réponse doit lire aussi `RuleSet::learned` en ne la laissant
  que durcir ; `secrets::rule` ne la lit jamais.
- **Seconde passe (2026-11-28, addendum de l'ADR-0145)** :
  - `src-tauri/src/hermes_bridge.rs` (upstream) : dans
    `delete_hermes_bridge_session`, la ligne
    `secret_sessions::forget(...)` devient
    `crate::code::forget_deleted_chat(&app, &request.session_id).await`
    (même nombre de lignes : le fichier est tenu à sa taille), qui oublie
    les secrets accordés au chat ET marque « run supprimé » les règles
    apprises de ses runs. À la re-fusion : garder l'appel après la
    suppression côté Hermes.
  - Fichiers fork : `code/rules/secret_index.rs` (`secret_named_by`, la
    règle de C3.5 pour un chemin du projet), `code/runs.rs`
    (`ids_for_session`), `code/mod.rs` (`forget_deleted_chat`),
    `code/learned/pass2_tests.rs`, `corpus/probes.json` et
    `probe_replies.jsonl`, `file-size-ratchet.json` (`held`),
    `scripts/file-size-ratchet.mjs`, `src/test/file-size-rules.ts`.
- **Troisième passe (2026-11-28, addendum de l'ADR-0145)** : une
  instruction est une phrase entière de la personne, recopiée ; le modèle ne
  fait que la désigner.
  - `src-tauri/Cargo.toml` : dépendance directe `unicode-security` 0.1.3
    (squelette des confusables UTS #39, MIT/Apache ; tire `unicode-script`).
  - `src-tauri/src/i18n.rs` (fork) : `Locale::ALL` devient public (les six
    titres de la section d'`AGENTS.md`).
  - `src-tauri/src/code/cli/engine_run.rs`, `cli/mod.rs` (fork) :
    `MAX_INSTRUCTIONS` et `INSTRUCTION_FILES` exportés dans le crate (la
    carte dit si Claude Code et opencode liront la ligne).
  - Fichiers fork ajoutés : `code/learned/context_scan.rs` (le scanner de
    Hermes, ses motifs lus par `include_str!` dans
    `code/auto/corpus/hermes_scanner/tools/threat_patterns.py`, livré
    compilé dans l'app sous la licence MIT de Nous Research, voir le
    `__init__.py` de ce dossier), `code/learned/pass3_tests.rs`,
    `code/auto/corpus/hermes_scanner/agent_context.py` (le chargement
    d'`AGENTS.md` du runtime figé, fixture de test). Retiré :
    `corpus/system-v2.txt`.
- **Quatrième passe (2026-11-29, addendum de l'ADR-0145)** : le fichier que
  le moteur lira, jugé par le moteur lui-même.
  - `src-tauri/src/hermes_bridge.rs` (upstream) : `HERMES_AGENT_INSTALL_COMMIT`
    devient `pub(crate)` (le runtime figé des tests est relié au pin), rien
    d'autre. `hermes_bridge/headless.rs` (fork) : `installed_hermes_command`,
    la commande du runtime que l'app lancerait, sans rien installer.
  - Fichiers fork : `code/repo_git.rs` et `repo_git_jail.rs` (`profile_for`,
    le profil de git pour un autre programme), `code/learned/runtime_judge.rs`
    et `runtime_judge.py` (le juge, lancé par l'interpréteur du runtime
    installé), `code/learned/pass4_tests.rs`,
    `code/auto/corpus/hermes_scanner/agent/` (les chargeurs de
    `prompt_builder.py` figés au pin, fixture de test ; remplace
    `agent_context.py`), `corpus/*.jsonl` (mesure `learned-rules-v5`).
  - À la montée du runtime : si `threat_patterns.py` ou les deux fonctions
    d'`agent_context.py` changent, les recopier (les deux tests de
    comparaison le disent) et refaire la mesure.
- **Cinquième passe (2026-11-29, addendum de l'ADR-0145)** : que ça marche
  dans l'app livrée.
  - `src-tauri/src/hermes_bridge.rs` (upstream) : `resolve_hermes_command`
    prend ses trois premières branches (surcharge, runtime embarqué, runtime
    géré au pin) de `headless::installed_hermes_runtime` ;
    `bundled_hermes_command_candidates` et `managed_hermes_command` lisent
    `runtime_layout` ; `pub(crate) mod runtime_layout;`. Le fichier y perd
    des lignes. À la re-fusion : garder une seule résolution, celle de
    `runtime_layout::installed_at`, pour le lancement et pour le juge.
  - Fichiers fork : `hermes_bridge/runtime_layout.rs` (la disposition d'un
    runtime : commande, interpréteur, sources ; le lanceur du bundle et le
    venv), `hermes_bridge/headless.rs` (`installed_hermes_runtime` remplace
    `installed_hermes_command`), `code/learned/folder.rs` (ce qui est vérifié
    avant le juge, et l'ordre de chargement porté pour la carte seule),
    `code/learned/pass5_tests.rs`, `corpus/audit_probes.json` et
    `audit_probe_replies.jsonl`, `corpus/*.jsonl` (mesure
    `learned-rules-v6`).
  - `scripts/bundle-hermes-runtime.sh` : la disposition (`place_python`,
    `lay_out_runtime`) est en deux fonctions, appelées par la construction
    et par `--lay-out-only <arbre>`, ce que les tests appellent. Le script
    Windows n'a pas été touché : sa disposition (`bin/hermes.exe`,
    `python/current/python.exe`) est lue par `runtime_layout`, sans test
    exécuté avant X1.

## Le Studio au service du code (lot C8.9, 2026-11-29, ADR-0148)

Un run de Code demande au Studio un jeu d'icônes iOS ou une image, avec un
devis ; la personne voit le prix sur une carte de la barre du run et choisit
Générer ou Refuser ; l'app fait les tailles et écrit les fichiers dans
l'étape de l'appel, comme des changements à relire.

- **Fichiers ajoutés** : `src-tauri/src/code/studio/` (`mod.rs`,
  `commands.rs`, `operator.rs`, `preset.rs`, `tests.rs`),
  `src/lib/code/studio.ts`, `src/components/code/RunStudio.tsx`,
  `src/styles/code-studio.css`, `src/test/code-studio.test.tsx`,
  `docs/adr/0148-…`.
- **Fichiers upstream modifiés** :
  - `src-tauri/src/lib.rs` : les deux commandes `code::studio::commands::*`
    dans la liste desktop seulement (déclarées dans
    `tests/shared_commands.rs`) ; pour rester sous le plafond de 2000
    lignes, les commentaires du deep-link (3 lignes en 2) et de
    launch-at-login (4 en 3) sont resserrés.
  - `CONTEXT.md` (« Studio request »), `docs/index.md` (ADR-0148,
    migration 093 inutilisée), `docs/parity/code.md` (une ligne).
- **Fichiers fork modifiés** : `carpe_diem/media.rs` (`media_http_client`
  visible dans le crate : la requête du Studio part du même client
  déclaré), `code/structure/{mod,mcp}.rs` (les deux routes, les deux
  outils, délai du serveur 120 → 600 s), `code/service/mod.rs` (le début
  d'un `studio_asset_generate` ouvre sa fenêtre, sa fin la ferme),
  `hermes/subrosa_code_mcp.py` (outils, routes, `STUDIO_TIMEOUT_S`),
  `hermes/subrosa_code.py` (`STUDIO_TOOL`, `studio_refusal`, le devis non
  encadré), `src/lib/code/trust-sources.json` (les deux outils `other`),
  `code/auto/authority_tests.rs` (un 5e faiseur de `PersonGesture`),
  `code/guard/mod.rs` (`reserved_usd`, `SpentReader`, `try_reserve_side`,
  `settle_side` : **hunks identiques** à ceux de C8.3, à ne garder qu'une
  fois à la fusion ; `guard_of_run` de C8.3 n'est pas repris),
  `code/mod.rs`, `code/service/tests.rs`,
  `src/components/agent/CodeModeControls.tsx`, `src/locales/*.json`.
- **À la re-fusion** : la liste `MAKERS` gagne `studio/commands.rs` (la
  garder triée avec celles de C8.4 et C8.5) ; si une autre branche touche
  au délai du serveur `subrosa_code`, garder 600 s (la carte attend
  8 minutes) ; un nouvel outil du serveur va dans `mcp::TOOLS`, dans
  `UNFRAMED_MCP` s'il n'écrit rien, et dans `trust-sources.json`.

## Le wiki privé du code (lot C8.3, 2026-11-27, ADR-0144)

- **Tout est côté fork**, rien dans `june-api/` : `src-tauri/src/code/wiki/` (lecture map-reduce, index hybride,
  empreintes, citations revérifiées, magasin scellé, clé de l'appareil, commande `code_wiki`, sous-commande
  `subrosa-code wiki`), l'outil `code_wiki_ask` de `hermes/subrosa_code_mcp.py` (route `/structure/wiki/ask` dans
  `code/structure/mod.rs`), l'étiquette `repo` dans `src/lib/code/trust-sources.json`, l'onglet Wiki du dock
  (`src/components/code/wiki/WikiPanel.tsx`, `src/lib/code/wiki.ts`, `src/styles/code-wiki.css`).
- **Fichiers amont touchés** : `src-tauri/src/lib.rs` (une ligne `code::wiki::commands::code_wiki` dans la liste
  desktop, déjà propre au fork ; deux lignes de commentaire du plugin autostart réunies en une pour le plafond de
  2000 lignes). Aucun autre.
- **`structure::walk`** : le parcours confiné est factorisé (`walk`), `files` (les langages connus) et
  `every_file` (tout fichier qu'un prédicat garde, pour le wiki) le partagent. Même ordre, mêmes refus.
- **Le banc** (`scripts/code-eval/codeeval/engines.py`) lance chaque run avec `SUBROSA_CODE_WIKI_EPHEMERAL=1` :
  le wiki d'une tâche est scellé par une clé du seul processus, jamais par le trousseau.
- **À la re-fusion** : un nouvel outil de `subrosa_code` va dans `structure::mcp::TOOLS`, dans le script et dans
  la table des étiquettes ; `code::wiki::` est dans la liste des préfixes propres au bureau de
  `tests/shared_commands.rs`.

## Après la fusion de C8.3 (le wiki du code, 2026-12-01)

- **Rien de neuf côté amont** : le wiki reste tout du côté fork (`code/wiki/`, `hermes/subrosa_code_mcp.py`, route `/structure/wiki/ask`, l'onglet Wiki du dock). Fichiers amont touchés par la fusion : `lib.rs` (une ligne `code::wiki::commands::code_wiki`, commentaire « Launch-at-login » resserré en deux lignes pour tenir le plafond de 2000 lignes), `Cargo.toml` (`Win32_Storage_FileSystem`).
- **`structure/mod.rs`** : le jeton d'un billet porte son `Grant { root, spawn }` (C8.3) ; `spawn_of_token` (C8.6, le conseiller) en est une vue, sans seconde table (`TOKEN_SPAWNS` supprimée). Un nouvel outil de `subrosa_code` va dans `mcp::TOOLS`, dans `UNFRAMED_MCP` s'il n'écrit rien, dans `trust-sources.json`.
- **`secret_index`** : `secret_named_by(id, index, home)` (C8.3) est la primitive ; la version booléenne de C8.4/C8.5 s'appelle `file_is_secret(root, relative, home)`. **Sous Windows le compte de liens est réel** : `shared_id`, `file_id_at` et `links_at` demandent à un handle (`GetFileInformationByHandle`), `name_count` est public, `confined::Root::link_count` (version sans descripteurs) l'utilise. Un handle qu'on ne peut pas ouvrir compte pour un seul nom (échec ouvert, rare).
- **`SetAside`** a deux champs de plus (`whole_file`, `line`) : les constructeurs de `learned/mod.rs` les écrivent.
- **À la re-fusion** : un test dont la garde est « Windows ne compte pas les liens durs » est périmé ; `code::wiki::` est dans la liste des préfixes propres au bureau de `tests/shared_commands.rs`.

## Les espaces Chat et Code de la barre latérale (lot X2, 2026-12-01, ADR-0153)

- **Tout est côté fork** : `src/components/sidebar/{SpaceSwitch,SpaceStage,CodeSpace,code-space-team,use-code-chats}`,
  `src/lib/code/space.ts`, `src/styles/code-space.css`, les jetons `--code-accent*` de `tokens.css`.
- **Fichiers amont touchés** : `src/components/sidebar/Sidebar.tsx` (la bascule, `SpaceStage` autour des listes de chats,
  une fonction `renderRow` qui remplace deux blocs identiques), `src/components/agent/AgentWorkspace.tsx` (UNE ligne :
  `listSessions: (branchesOf) => listHermesSessions({ branchesOf })`), `src/lib/{tauri,hermes-adapter,hermes-turn-rewrite-actions}.ts`
  (`branchesOf`), `src/components/shortcuts/ShortcutsSheet.tsx` (deux raccourcis), `src-tauri/src/hermes_bridge.rs`
  (`branches_of` dans la requête des sessions ; les trois blocs `trim/filter` repliés en une fermeture pour tenir le plafond),
  `src-tauri/src/hermes_bridge/{home_split,code_runtime}.rs`.
- **À la re-fusion** : garder la ligne d'`AgentWorkspace`, le paramètre `branches_of` retiré avant la liste fusionnée, et le test
  `the_list_of_chats_never_reads_a_runs_home` (la liste générale ne lit toujours pas le home d'un run).

## La bifurcation d'un chat en mode Code suit le run de sa source (lot X2, passe 2, 2026-12-02, ADR-0153)

- **Tout est côté fork** : `src-tauri/src/code_review/{branch,branch_tests}.rs`, `hermes_bridge/code_handoff_branch_tests.rs`,
  `src/components/code/CodeSpaceMark.tsx`, `chooseWorkingFolder` dans `src/lib/agent-session-working-dir.ts`.
- **Fichiers amont touchés** : `src/components/agent/AgentWorkspace.tsx` (le sélecteur de dossier passe par
  `chooseWorkingFolder`, une ligne `pickFolder` ; le fichier n'a pas grossi), `src-tauri/src/code/service/mod.rs`
  (`alias_branch`, `run_for` regarde la source d'une bifurcation), `hermes_bridge/{code_runtime,code_handoff,home_split}.rs`,
  `code_review/mod.rs` (`store_in` résout la bifurcation vers sa source), `code/meeting/commands.rs` (`code_meeting_branched`
  enregistre la bifurcation).
- **À la re-fusion** : garder `store_raw` pour tout code qui écrit un enregistrement au nom d'un chat précis, et le test
  `the_list_of_chats_never_reads_a_runs_home` (la fusion des deux homes ne lit toujours pas un run ; seule
  `with_followed_branches` lit les ids que l'app a enregistrés).

## X2, passe 3 : ce que l'audit indépendant a trouvé (2026-12-02, ADR-0153 et ADR-0090, addenda)

- **Tout est côté fork** sauf : `src/components/sidebar/Sidebar.tsx` (une ligne : `useSpaceShortcut(!inSettings)`, le fichier
  n'a pas grossi), `hermes_bridge/code_runtime.rs` (`connect` devient `connect_with` sur un `ConnectEnv`, `take_in_core`,
  `give_back_core`, `settle_hand_back`), `code_review/mod.rs` (`start_on_record`), `code/meeting/commands.rs`
  (`code_meeting_branched` appelée sans bifurcation nommée est le contrôle fait AVANT que le runtime bifurque ; `lib.rs`
  n'a pas bougé : il est au plafond de 2000 lignes, une commande de plus l'aurait fait grossir).
- **À la re-fusion** : `connect_with` est la seule porte de `code_runtime_connect` (un test lui fait demander au faux
  environnement ce qu'elle demande, et il ne doit jamais nommer une bifurcation) ; le `forget_run` d'un home ne part que de
  `settle_hand_back` (l'arrêt et le balayage de lancement y passent tous les deux) ; la liste des gestes qui démarrent ou
  arrêtent un run est fermée à deux (`code_review_start`, `code_review_stop`) et un test la tient.
- **Phrases** : une phrase de Rust de plus (`code_branch_meeting`), traduite dans les cinq langues.

## Chaîne d'approvisionnement 1.98 : SQLite 3.54 et sqlx 0.9 (2026-12-04)

- **Rendu des REAL dans les corps de la synchro.** SQLite 3.46 (1.97.x) écrit un REAL en JSON avec quinze chiffres
  significatifs (`0.1+0.2` devient `0.3`), SQLite 3.54 les écrit tous (`0.30000000000000004`). Mesuré (banc à deux
  appareils, vrai code de synchro, 496 lignes `health_days` à 3 REAL) : rien n'est renvoyé après la mise à jour (les
  déclencheurs ne partent que sur une écriture locale d'une colonne qui voyage, une ligne reçue s'applique sous
  `applying=1`) et il n'y a pas de ping-pong. Le seul effet était un faux conflit : sans correctif, l'appareil 1.97.x
  gardait 492 cartes de conflit sur 496 lignes après une édition identique et simultanée.
  - **Décision (option 1, passe 3) : pendant la coexistence, la tête écrit les REAL comme 1.97.x** (`fifteen_digits_sql`
    dans `row_json`, `sync.rs` : `json(printf('%!.15g', col))` pour un REAL de moins de 1e308 ; un entier, un texte et
    le reste passent tels quels). Mesure du même banc : cartes sur l'appareil 1.97.x **492 → 2**, aucun renvoi (`reinstall` : 0 tour), aucun écho (une révision par ligne et par édition), aucune
    dérive après la première réception. Ce que cela perd, 1.97.2 le perdait déjà et à l'identique : deux appareils de la
    tête qui échangent des REAL finissent à moins de 1e-14 en relatif l'un de l'autre (468 lignes sur 496, 40 ulps au
    plus, exactement les chiffres de 1.97.x contre 1.97.x). Aucune colonne REAL du schéma ne porte une grandeur où cela
    compte (pas, minutes, battements, kilos, crédits, dollars).
  - **Les 2 cartes résiduelles** viennent de deux valeurs proches de 1e23 (`1e23` et `2.9999999999999997e+23`), non d'un
    défaut de la branche : au-delà de 1e22, le `printf('%!.15g')` de SQLite 3.54 ne rend pas la même chaîne que le rendu
    JSON de SQLite 3.46 (3.54 garde `2.9999999999999997e+23`, 3.46 écrit `3e+23`). C'est une différence de moteur, propre
    aux valeurs de 1e22 et plus ; les 6 cartes de 1.97.x contre 1.97.x ont une autre origine. Aucune colonne du schéma
    n'approche cette grandeur.
  - **Coût mesuré de l'option à quinze chiffres** : en tête contre tête, 468 lignes sur 496 finissent divergentes, à 40
    ulps au plus entre deux appareils de la tête (0 sans l'option). C'est un déplacement unique à la première réception
    (l'appareil récepteur stocke le nombre arrondi à quinze chiffres, non celui de l'émetteur), jamais cumulatif.
  - **Règle pour tout REAL synchronisé, présent ou futur** : aucune valeur ne doit dépasser 1e15 en nombre entier (au-delà,
    l'arrondi à quinze chiffres perd des unités : un identifiant ou un horodatage en ms ne se stocke pas en REAL) ni
    atteindre 1e22 (au-delà, les deux moteurs ne rendent plus la même chaîne, voir ci-dessus). Un test épingle la garde
    `abs < 1e308` (`a_real_number_of_1e308_or_more_leaves_the_outbox_unrounded`).
  - **À retirer (`fifteen_digits_sql` devient l'identité)
    quand plus aucun appareil 1.97.x ne synchronise** : les REAL repartiront avec tous leurs chiffres, que
    `float_roundtrip` relit à l'identique.
  - **`serde_json` avec `float_roundtrip`** (`src-tauri` et `june-api`) : sans lui, 11,7 % des textes à dix-sept chiffres
    de SQLite 3.54 étaient relus à un ulp près. Test : `every_digit_sqlite_writes_is_read_back_exactly` (10 000 REAL
    aléatoires, `0.21000000000000002`, bit à bit).
  - **La comparaison « identique » d'un conflit se fait à quinze chiffres** (`at_fifteen_digits`), donc à environ 1e-14
    près en relatif : une vraie modification qui ne diffère qu'au 16e chiffre est prise pour identique, sans carte. Les
    entiers sont comparés exactement. Aucune colonne REAL du schéma n'y est sensible.
  - Tests (`sync_tests.rs`) : `a_real_number_leaves_the_outbox_in_the_form_1_97_writes`,
    `ten_thousand_real_numbers_cross_the_outbox_bit_for_bit` (10 000 REAL aléatoires à travers les vrais déclencheurs,
    égalité bit à bit avec la forme à quinze chiffres de SQLite), `every_digit_sqlite_writes_is_read_back_exactly`,
    `the_fifteen_digit_comparison_has_its_exact_shape`, `a_column_the_table_does_not_have_is_refused_with_its_code`,
    `updating_to_the_new_engine_resends_no_row_already_sent`,
    `two_devices_on_two_versions_do_not_send_a_row_back_and_forth`, `an_identical_row_in_two_forms_settles_without_review`.
    Ne pas normaliser en `%.17g` : cela changerait aussi la forme de valeurs triviales (`0.1`).
- **`archive.rs`** : `columns`, `dump_table` et `restore_table` refusent tout nom hors `ARCHIVED_TABLES` (garde locale) ;
  `columns` et `restore_table` sont privées. Les colonnes d'un INSERT viennent du schéma vivant, jamais du fichier : deux tests
  de `archive::tests` le tiennent.

## La boucle de l'équipe (lot C7.5, 2026-11-30, ADR-0132, migration 095)

Les sept phases d'une équipe sont des lignes (`code_team_loops`, `code_team_lines`),
pilotées par l'app (`src-tauri/src/code/team/orchestrator/`) : l'écriture de la ligne d'un
appel payant, avec sa réservation sur le plafond du rôle et le budget de la carte, précède
l'appel ; un redémarrage lit une ligne restée ouverte comme perdue (comptée, jamais rejouée
sauf en reprise comptée, deux par carte puis le pilote) ; un tour à la fois par carte, un
écrivain par arbre (index partiels) ; tout ce qui est illisible arrête la boucle. Le
balayage du lancement l'appelle (`background::sweep`).

Fichiers amont ou partagés touchés (à relire à un re-merge) :
- `src-tauri/src/background.rs` : un appel, `#[cfg(desktop)]`, après `sweep_left_homes` ;
- `src-tauri/src/lib.rs` : quatre commandes de la boucle dans la liste desktop, et quatre
  commentaires resserrés (le plafond de 2000 lignes ne bouge pas) ;
- `src-tauri/src/db/migrations.rs` : 095 à la suite de 087 ;
- `src-tauri/src/code/team/cards.rs` : `create_more` (le replan du pilote) ;
- `src-tauri/src/council/checks/{exec_on_green,deps}.rs` et `hermes_bridge/sandbox_profile.rs` :
  portage (la fifo de l'exécution séparée n'existe que sous Unix, deux fonctions de profil
  et un test réservés à macOS) ; les passes de C7.3/C7.4 ne les touchent pas.
- locales : 14 phrases de la boucle dans les six langues et `backend-messages.json`.

## Des codeurs en parallèle (lot C7.7, 2026-11-30, ADR-0132 et ADR-0014, addenda, migration 097)

Les cartes d'une équipe dont les périmètres principaux diffèrent travaillent à la fois, chacune
dans un worktree git de `<dossier accordé>/.subrosa/worktrees/<carte>` (un seul dossier accordé,
donc aucun redémarrage, ADR-0014) ; l'écriture hors de l'arbre est vue par un diff, la carte est
mise en pause, le pilote sérialise ; les fusions sont mécaniques, en série, après le contrôle.
Tout est dans `src-tauri/src/code/team/parallel/` ; la boucle (`orchestrator/`) n'en sait que
ce qu'`orchestrator/parallel_glue.rs` et `plan_set.rs` lui disent, et une boucle `parallel = 0`
est celle de C7.5, inchangée.

Fichiers amont ou partagés touchés (à relire à un re-merge) :
- `src-tauri/src/hermes_bridge.rs` : la comparaison du dossier de travail (`working_dir_matches`)
  est la fonction `hermes_working_dir::serves`, extraite à l'identique pour que ADR-0014 se teste ;
- `src-tauri/src/hermes_working_dir.rs` : `serves`, et `validate_for_tests` (tests seulement) ;
- `src-tauri/src/code/git_panel/git.rs` : `Repo::run_raw` (la sortie entière, avec des variables) ;
- `src-tauri/src/db/migrations.rs` : 097 ; `src-tauri/migrations/097_code_team_parallel.sql` ;
- `src-tauri/src/code/team/orchestrator/` : `Line.tree`, `LoopRow.parallel`, `Start.parallel`,
  `Launch.parallel`, `Outcome::Escaped`, `Next::Merge`, `Decision::Serialize`, la méthode
  `Effects::team_data_dir` (par défaut `None`), le tour du codeur d'une carte parallèle ;
- `src-tauri/src/code/team/commands.rs` : `parallel` au départ, l'action `serialize` ;
- `src/lib/code/team-digest.ts` et les locales : le mot `escaped` et les phrases du lot.
- Aucune commande de plus dans `lib.rs`.

## Fichiers amont et lots du plan Code que les sections ci-dessus ne nomment pas (audit de la documentation, 2026-12-03)

Relevé fait en comparant `git diff --name-only` entre `main` et la tête de la fusion aux fichiers qui existent aussi chez June amont.

| Fichier amont | Ce que le plan Code y a changé | À la re-fusion |
|---|---|---|
| `docs/adr/0006-embed-hermes-sandboxed-runtime.md` | Addendum du 2026-10-25 : la prison n'écrit plus tout son home (ADR-0140). | Réappliquer l'addendum. |
| `src/test/app-meeting-start.test.tsx`, `src/test/app-notes-reliability.test.tsx`, `src/test/app-shortcut.test.tsx` | Deux mocks de plus dans le module `tauri` factice : `hermesQuarantineNotice` et `dismissHermesQuarantineNotice` (ADR-0140). | Réappliquer les deux lignes. |
| `src/test/mcp-oauth.test.tsx` | Le champ `authUrlUnverified` et son test (déjà décrit pour `use-mcp-oauth.ts`). | Réappliquer. |
| `src/test/agent-chat-runtime.test.ts` | Un test : pas de « toujours » sur un check dont la recette Make n'a pas convenu (lot C1.5). | Réappliquer. |

- **Lot C8.6 (le routeur et l'oracle, ADR-0149)** : le code vit dans `src-tauri/src/code/router/` (fichiers neufs). Le seul fichier amont qu'il touche est `src-tauri/src/db/migrations.rs` (la migration 094, un compteur sur `code_runs`). Rien d'autre à réappliquer.
- **Lot C7.6 (la surface de l'équipe, ADR-0132, addendum du 2026-11-30)** : fichiers neufs sous `src/components/code/team/`, `src/lib/code/` et `src-tauri/src/code/team/`. Fichiers amont touchés : `src-tauri/src/lib.rs` (les commandes `code_team_*`, dans la liste de bureau seulement), `src/main.tsx` (l'import de `./styles/code-team.css`) et `src-tauri/src/db/migrations.rs` (la migration 096).

## Export PDF et Word des notes (2026-12-04, ADR-0176)

Tout est côté fork, rien dans `june-api/`.

- `src-tauri/src/note_document/` : `read.rs` (portage de `markdownToDoc`,
  tenu par `tests/fixtures/note-markdown-v1.json` que
  `src/test/note-document-conformance.test.ts` écrit avec
  `SUBROSA_WRITE_NOTE_FIXTURE=1`), `pdf/` (mise en page native ; polices
  standard WinAnsi pour le texte occidental, `pdf/fonts.rs` pour le reste :
  polices système découvertes à l'exécution, mises en forme par rustybuzz,
  réordonnées par unicode-bidi, sous-ensembles embarqués par subsetter, emoji
  couleur en images ; addendum de l'ADR-0176), `word.rs` (styles, numérotation, champ TOC),
  `assets.rs` (images de note par id ; une image encore en cours,
  `note-job:`, s'imprime comme un cadre avec son prompt), `export.rs` (commande partagée
  `note_export_document`, déplacée de `research/export.rs`), `sample.rs`
  (note de 38 pages pour les tests ;
  `SUBROSA_EXPORT_SAMPLE_DIR=… cargo test --lib export_sample -- --ignored`).
- `crate::docx` reste l'écrivain de `make_document` (gabarit web ADR-0090) ;
  `markdown_to_docx` n'est plus appelé par le rapport de recherche.
- Front : `src/lib/note-export.ts` (papier préféré, libellés traduits),
  `NoteExportMenu.tsx` (PDF, Word, Markdown, papier, résultat),
  `NoteDetailScreen.tsx` (feuille Exporter sur téléphone),
  `src/styles/note-export.css`. `src/lib/note-pdf.ts` (impression webview)
  est supprimé.
