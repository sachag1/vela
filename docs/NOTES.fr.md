# Vela : notes de conception

Ce que fait Vela, comment il est fait, et les pièges déjà rencontrés. Le
README (en anglais) est à la racine.

Un navigateur pour Windows, dans l'esprit d'Arc et de Zen : une barre latérale,
des espaces, des onglets, et le moins d'interface possible autour de la page.

Vela est né d'[Orbit](https://github.com/emilnator/orbit), le navigateur pour
Mac d'Emil : une coquille en Rust et [gpui](https://www.gpui.rs/) (l'interface
de l'éditeur Zed) autour de Chromium. Orbit n'est pas prévu pour Windows ;
Vela est son portage, avec ce que Windows permet en plus.

**État : publiée, avec des mises à jour signées.** Le niveau à tenir (qualité,
sécurité, vitesse) est dans [STANDARDS.md](../STANDARDS.md) : le relire avant
de publier. L'application
(`app/`) tourne sur WebView2, le moteur d'Edge livré avec Windows : codecs,
DRM, passkeys et mises à jour de sécurité viennent de Microsoft. Les deux
prototypes de `spikes/` ont servi à choisir ce moteur ; ils restent pour
mémoire.

## Ce que fait Vela aujourd'hui

- **La page, et rien d'autre.** Elle occupe toute la fenêtre. La barre
  latérale glisse par-dessus quand la souris touche le bord gauche (durées dans
  `app/src/browser.rs` et `motion.rs`) ; le bandeau des boutons de
  la fenêtre descend quand elle touche le bord du haut. Tout le reste
  (navigation, adresse, onglets, espaces) est dans la barre latérale.
  `Ctrl+S` la fixe ou la libère. La page n'est jamais redimensionnée par ces
  mouvements.
- **Bloqueur de publicité** : uBlock Origin Lite, chargé comme extension du
  moteur (`app/src/blocker.rs` le télécharge depuis son dépôt officiel et
  vérifie son empreinte ; Vela charge au démarrage toute extension
  décompressée trouvée dans `%LOCALAPPDATA%\Vela\Extensions`). Son panneau de
  réglages s'ouvre depuis les réglages de Vela.
- **Pubs de Twitch** : le script vaft (`app/src/twitch_vaft.js`, MIT), réglage
  « Bloquer les pubs de Twitch ». Jamais confirmé sur une vraie pub.
- **Noir et gris foncé, verre discret** : la réfraction et la matière des
  boutons du portfolio de l'auteur (`crates/vela-shell/src/glass.rs`).
- **Espaces, Essentials, onglets épinglés, onglets**, comme dans Zen. Un
  onglet épinglé n'a pas de page tant qu'on ne l'ouvre pas.
- **Barre de commande** (`Ctrl+T`, `Ctrl+L`) : adresse ou recherche,
  complétion depuis l'historique, onglets ouverts, historique et favoris,
  suggestions du moteur de recherche, calculatrice, commandes, mots-clés
  (`gh`, `yt`, `w`), et « Demander à l'IA » (`ai …`, `Ctrl+E`, `Ctrl+Entrée`).
- **Raccourcis** : ceux d'Orbit, Cmd devenant Ctrl (`app/src/keys.rs`).
- **Import** depuis un autre navigateur : `app/src/import.rs` (pas les mots de
  passe). Celui d'Arc n'a été essayé que sur des fichiers fabriqués.
- **Session** gardée dans `%LOCALAPPDATA%\Vela` (`session.json`, `history.tsv`,
  `bookmarks.tsv`, `icons/`, `Profile/` pour WebView2, `settings.json` facultatif).

## Ce qu'il y a

```
app/                   l'application
  src/main.rs          démarrage : le moteur d'abord, gpui ensuite
  src/engine.rs        WebView2 sur son propre fil (pages, cadre, événements)
  src/browser.rs       la fenêtre : page, barre latérale, barre de commande
  src/command_bar.rs   les lignes proposées pour ce qui est tapé
  src/keys.rs          commandes et raccourcis
  src/store.rs         session, historique, adresses, calculatrice
  src/import.rs        import depuis un autre navigateur
  src/text_input.rs    champ de texte (exemple de gpui, Apache-2.0)
crates/vela-shell/     ce qui ne dépend pas du moteur
  src/glass.rs         le verre liquide (calcul de liquid-glass-js, porté en Rust)
  src/frame.rs         la fenêtre native dans laquelle le moteur dessine
  src/trace.rs         repères de temps depuis la création du processus
  vela.exe.manifest    manifeste Windows
site/                  le site
backend/               le côté serveur de la synchronisation
vendor/gpui/           gpui 0.2.2, modifié pour Vela
tools/                 traductions, polices et essai local du site
spikes/                les deux prototypes de moteur (WebView2, CEF)
bench/                 mesures et essais (voir « Ce que touchent les essais »)
```

## Compiler

Il faut Rust (MSVC, essayé avec 1.100.1) et le développement C++ de Visual Studio avec le SDK Windows. CMake
et Ninja ne servent qu'au prototype CEF.

```powershell
$env:CEF_PATH = 'C:\vela\.cef'   # où CEF (≈ 600 Mo) est téléchargé une fois
cargo test --locked -p vela -p vela-shell            # les tests, comme sur GitHub
cargo build --release -p vela          # l'application, pour travailler
cargo build --locked --profile dist -p vela          # celle qui est publiée
cargo build --release -p vela-wv2 -p vela-cef   # les prototypes
```

Le prototype CEF a besoin des fichiers de Chromium à côté de l'exécutable :
copier dans `target\release` les `.dll`, `.pak`, `.dat`, `.bin`, `.json` et le
dossier `locales` de `.cef\<version>\cef_windows_x86_64`.

## Variables pour les essais

Les variables `VELA_DEBUG_PORT`, `VELA_DEV_ACTIONS`, `VELA_FAKE_VERSION`,
`VELA_UPDATE_REPO`, `VELA_EXTENSIONS_DIR`, `VELA_DOWNLOAD_DIR`, `VELA_DEV_FEED`,
`VELA_MOTION_SLOW`, `VELA_MOTION_OFF`, `VELA_CAPTURE_DIR`, `VELA_CLIPBOARD_FILE`,
`VELA_UPDATE_EVERY`, `VELA_BRAIN_URL`, `VELA_RECALL_LOCAL`, `VELA_TOUR_ALL`,
`VELA_REGISTRY_TEST`, `VELA_SYNC_SERVICE`, `VELA_SLEEP_AFTER`,
`VELA_UPDATE_BASE`, `VELA_UPDATE_KEY` et `VELA_PRIVATE_ACTIONS`
n'existent que dans un programme
compilé avec `cargo build --release -p vela --features dev-tools` (c'est ce
que demandent les outils de `bench/`). Une version publiée les ignore.

| Variable | Effet |
|---|---|
| `VELA_DEV_BACKGROUND=1` | La fenêtre s'ouvre hors de l'écran, sans prendre le focus. **À mettre pour tout essai automatique** : sans elle, chaque lancement passe devant ce que fait l'utilisateur. |
| `VELA_DATA_DIR` | Dossier de données (session, historique, profil). Sinon `%LOCALAPPDATA%\Vela`. **À mettre pour tout essai**, sur une copie. |
| `VELA_DEV_ACTIONS` | Actions jouées au démarrage, pour les essais : `peek;bar;type:you;enter;select:1;space:1;dock;close`. |
| `VELA_DEV_FEED` | Fichier lu en continu : chaque ligne ajoutée est une action, jouée pendant que Vela tourne. |
| `VELA_MOTION_SLOW=8` | Ralentit les animations d'autant, pour les regarder image par image. |
| `VELA_MOTION_OFF=1` | Comme si Windows demandait de réduire les animations. |
| `VELA_CAPTURE_DIR` | Dossier des captures de page, à la place de `Images\Vela`. |
| `VELA_CLIPBOARD_FILE` | Fichier qui reçoit ce qu'une capture aurait mis dans le presse-papiers. **À mettre pour tout essai de capture.** |
| `VELA_UPDATE_EVERY` | Délai entre deux recherches de mise à jour, en secondes. |
| `VELA_BRAIN_URL` | Autre adresse pour le modèle qui range les onglets. |
| `VELA_RECALL_LOCAL=1` | Laisse l'index de recherche lire les pages servies par ce PC, qu'il ignore sinon. |
| `VELA_TOUR_ALL=1` | Montre toutes les étapes du tour de bienvenue. |
| `VELA_PROFILE_DIR` | Dossier du profil WebView2 seul. |
| `VELA_DEBUG_PORT` | Ouvre le protocole DevTools sur ce port. Essais seulement : tout programme local pourrait alors piloter le navigateur. |
| `VELA_EAGER=1` | Charge tous les onglets au démarrage (prototypes seulement). |
| `VELA_MUTE=1` | Coupe le son. |
| `VELA_DOWNLOAD_DIR` | Dossier où ranger les fichiers téléchargés, à la place du vrai dossier Téléchargements. **À mettre pour tout essai de téléchargement.** |
| `VELA_AUTOPLAY=1` | Lit un média sans clic (`--autoplay-policy=no-user-gesture-required`), pour `bench/media_test.html`. |
| `VELA_TRACE` | Fichier où écrire les repères de temps. |
| `VELA_REGISTRY_TEST=1` | Inscrit Vela comme navigateur ailleurs que dans les vraies clés de Windows. **À mettre pour tout essai.** |
| `VELA_SYNC_SERVICE` | Adresse d'un faux service de synchronisation local (`bench/sync_mock.py`). |
| `VELA_SLEEP_AFTER` | Délai avant la mise en veille d'un onglet, en secondes. |
| `VELA_UPDATE_BASE`, `VELA_UPDATE_KEY` | Dossier et clé publique d'un dépôt de mises à jour d'essai. |
| `VELA_PRIVATE_ACTIONS` | Comme `VELA_DEV_ACTIONS`, pour la fenêtre privée. |
| `VELA_CEF_STYLE=alloy` | CEF en style Alloy, pour comparer (prototype seulement). |

## Ce que touchent les essais

- **Le vrai service de synchronisation** : `bench/sync_test.py` crée des comptes
  dans la vraie base. Demander avant de le lancer ; les autres essais de
  synchronisation passent par `sync_mock.py`.
- **Tous les programmes du même nom** : `probe_all.py`, `errlog.ps1` et
  `shot.ps1` arrêtent ce qu'ils visent par son nom. Ils datent des prototypes :
  ne pas les lancer sur `vela.exe`.
- Les autres pilotent une fenêtre cachée sur un dossier de données à part, à
  condition que l'exe soit compilé avec `dev-tools` : sans lui, les variables
  du tableau sont ignorées et l'essai toucherait le vrai Vela.

## Ce que les prototypes ont appris (les mines déjà trouvées)

- **Ne jamais arrêter Vela par son nom (`taskkill /IM vela.exe`) pendant un
  essai** : l'utilisateur peut avoir le sien ouvert. Arrêter seulement le
  processus lancé et ses enfants, par son numéro. Pour recompiler
  pendant qu'il s'en sert : renommer `target\release\vela.exe`, Windows le
  permet pour un programme en cours.
- **uBlock ne fait pas échouer toutes les publicités** : les scripts connus de
  Google sont détournés vers une réponse vide de l'extension. Un essai qui
  attend une erreur réseau conclut à tort que rien n'est bloqué
  (`bench/adblock_google.mjs` regarde où la requête aboutit).

- **L'initialisation de gpui prend à elle seule 450 à 600 ms** sur Windows
  (`Application::new()` : Direct3D, polices). Le moteur est donc lancé avant,
  sur son propre fil : la première page est chargée vers 350 ms, avant même
  que la fenêtre existe (vers 600 ms). Aller plus vite demande de modifier gpui.
- **WebView2 exige que le parent d'une page appartienne au fil qui l'a créée.**
  Rattachée à une fenêtre d'un autre fil, la page devient une fenêtre à part,
  visible sur le bureau. Le cadre de page est donc créé par le fil du moteur,
  caché, puis glissé dans la fenêtre de l'interface (`PageFrame::detached`).

- **gpui dessine au-dessus des fenêtres enfants.** Dans gpui 0.2.2, la couche
  DirectComposition de la fenêtre est créée « topmost » : une page posée en
  fenêtre enfant est recouverte. Vela s'en sert : l'interface laisse un trou
  transparent à l'emplacement de la page, la page se voit dessous, et gpui
  peut peindre par-dessus (les coins arrondis de la page sont peints ainsi,
  lissés). Les versions récentes de gpui ont inversé ce réglage : à garder en
  tête au moment de changer de version.
- **Sans la section de compatibilité Windows 10 dans le manifeste, le
  processus graphique de Chromium s'arrête en boucle** (code 0x80000003, sans
  message). Le manifeste que gpui incorpore n'a pas cette section : sa
  fonction `windows-manifest` est coupée et chaque exécutable incorpore
  `vela.exe.manifest`.
- **Remplacer `--disable-features` fait planter CEF** : il éteint lui-même des
  fonctions par ce drapeau. Il faut ajouter à la liste, pas la remplacer.
- **CEF garde un seul processus par profil** : un second lancement sur le
  même profil rend la main au premier et `initialize()` échoue.
- **Les processus enfants de Chromium survivent parfois à leur parent** quand
  on le tue : arrêter l'arbre du processus lancé (`taskkill /T /PID`), jamais
  par nom.

## Licence

GPL-3.0, comme Orbit, dont Vela reprendra du code. Le calcul du verre vient de
[liquid-glass-js](https://github.com/dashersw/liquid-glass-js) (MIT).

## Comptes et synchronisation

- Service : un projet Supabase (région Francfort). Tout le côté serveur est
  dans `backend/schema.sql` : une table `sync` (une ligne par compte, protégée
  par ligne) et une fonction `delete_account`. À rejouer tel quel dans
  l'éditeur SQL pour recréer le service.
- Côté appli : `app/src/account.rs` (réseau, jeton chiffré par Windows, fusion)
  et `app/src/browser/account_view.rs` (écran Compte, synchronisation).
- Vela demande au service quelles méthodes de connexion sont ouvertes
  (`/auth/v1/settings`) : activer Google, GitHub ou l'e-mail dans le tableau
  de bord suffit à les faire apparaître, sans nouvelle version.
- Adresse de retour des connexions Google et GitHub : `https://vela.localhost/signed-in`
  (inscrite dans « Redirect URLs »). Elle n'existe pas : le moteur arrête la
  navigation et donne le code à la fenêtre.
- L'e-mail par code demande un service d'envoi (SMTP) branché sur le projet :
  sans lui, Supabase n'écrit qu'aux membres de l'organisation et n'envoie
  qu'un lien.
- Essais : `bench/sync_test.py` joue deux ordinateurs sur un compte anonyme.
  Il faut activer « Allow anonymous sign-ins » le temps de l'essai, puis le
  recouper et supprimer les comptes d'essai.

## Synchronisation en direct et appareils

- Côté serveur : `backend/migrations/20261211_realtime_sync.sql` (repris dans
  `schema.sql`). Tables `devices` (les appareils du compte) et `device_tabs`
  (les onglets ouverts, un document par appareil, que seul cet appareil
  écrit). Des déclencheurs envoient par `realtime.send` une petite note
  (« quoi a changé, sur quel appareil ») sur le canal privé `vela:<compte>` ;
  jamais les données, que chaque appareil relit par REST sous les règles par
  ligne. Rien à activer dans le tableau de bord : pas de publication
  « Postgres Changes », seulement Realtime (allumé par défaut).
- Côté appli : `app/src/sync/` — `model.rs` (tout ce qui se décide sans
  réseau, et ses tests), `service.rs` (REST), `realtime.rs` (le websocket
  Phoenix, tungstenite bloquant), `mod.rs` (le fil `vela-sync` et sa poignée
  `Live` pour la fenêtre). L'écran est `browser/devices_view.rs`.
- Espaces, épinglés et réglages restent le document unique de la table `sync`
  et sa fusion à trois (`account.rs`). Ce qui est nouveau : l'écriture est
  conditionnelle (`updated_at` inchangé, sinon on relit et on refusionne), et
  une note « shared » fait synchroniser les autres appareils tout de suite au
  lieu d'attendre leur prochaine relecture.
- Onglets ouverts : chaque appareil publie les siens une seconde après le
  dernier changement (cinq si seule la position dans une page a bougé), sous
  un numéro `rev` qui ne recule jamais. Hors ligne, seul le dernier état
  attend ; il part au retour, après une réinscription et une relecture
  complète. Reconnexion : 1 s, puis le double jusqu'à 60 s, avec du hasard.
- Une page chargée ici ne change ni ne se recharge jamais à cause d'un autre
  ordinateur (`keep`, `sync/open.rs`) : l'adresse plus récente du compte y
  reste, et sert à la prochaine ouverture de l'onglet. L'espace et l'adresse
  se fusionnent séparément, pour qu'un déplacement fait ici ne renvoie pas
  une vieille adresse. Essai : `bench/self_reload_test.py`.
- Une page qui se recharge laisse une ligne au journal (numéro de page, geste
  ou page seule, affichée ou non), jamais son adresse.
- Reprise : `position.js` (injecté avec `media.js`) dit à la fenêtre la part
  de page défilée et l'instant de la vidéo ; `Cmd::Restore` les remet à la
  fin du chargement. YouTube passe par `t=` dans l'adresse ; Netflix,
  Disney+, Prime Video, Max et Spotify ne sont pas déplacés
  (`model::site_resumes_itself`) : leur lecteur reprend seul depuis le compte
  du site, et un `currentTime` forcé y casse la lecture.
- Retirer un appareil (`revoke_device`) : ses onglets sont effacés, sa ligne
  marquée, sa session Supabase supprimée (plus de renouvellement de jeton) ;
  les règles restrictives `session_revoked()` lui ferment tout de suite les
  tables et le canal, sans attendre la fin de son jeton (une heure). Il le
  voit à sa prochaine inscription (« device revoked »), oublie le compte et
  le dit. La ligne marquée est purgée après 30 jours.
- Un jeton, deux fils : le fil de synchronisation et la fenêtre renouvellent
  le même jeton à usage unique. `account::RENEWING` les met l'un derrière
  l'autre, et chacun reprend celui que l'autre vient d'écrire sur le disque.
- Pas de chiffrement de bout en bout : il faudrait une clé que seuls les
  appareils connaissent, donc une phrase secrète à saisir sur chacun (la
  connexion Google, GitHub ou par code ne donne aucun secret d'où la dériver)
  et la perte des données si on l'oublie. À faire comme option si demandé :
  chiffrer `data` des deux tables avec une clé dérivée de cette phrase ; le
  serveur n'a besoin d'aucun champ en clair.
- Essais sans le vrai service : `bench/sync_mock.py` le remplace (un compte
  en mémoire, REST et websocket), `VELA_SYNC_SERVICE=http://127.0.0.1:8765`
  y envoie une version `dev-tools`, et `bench/live_test.py <vela.exe>
  <dossier>` joue deux appareils de bout en bout, en arrière-plan. Actions
  d'essai : `live:state`, `live:continue`, `live:expand`, `live:remove`,
  `live:off`, `live:tabs-off`, `live:rename=Nom`, `settings:devices`.

## Extensions du Chrome Web Store

- `app/src/extensions.rs` : lit les dossiers de `<données>/Extensions`
  (manifeste, noms `__MSG_…__`), reconnaît un lien du Store, télécharge le CRX
  (`clients2.google.com/service/update2/crx`), le décompresse dans
  `<id>.nouveau` puis le met en place sous `<id>`. Il retire `_metadata` (le
  moteur refuse une extension décompressée qui en contient), refuse le
  Manifest V2 et ajoute au manifeste la `key` du CRX : l'en-tête CRX3 est un
  message protobuf, on garde la clé publique dont le SHA-256 (16 premiers
  octets) vaut le `crx_id`. Sans `key`, l'identifiant serait tiré du chemin.
  La signature RSA du paquet est vérifiée avec cette clé (par Windows, CNG)
  avant de décompresser quoi que ce soit.
- Une extension venue du compte n'est jamais installée d'office : un bandeau
  la nomme et demande, une fois par extension. Un refus est gardé sur ce PC
  (`declined` dans l'état de synchronisation) et ne la retire pas du compte.
  Essai : `bench/extensions_ask_test.py`.
- Moteur : `Cmd::ExtensionEnable` / `ExtensionRemove` retrouvent l'extension
  par son `Id()` ; `Event::Extensions` donne l'état (activée ou non) après
  chaque synchronisation ou changement. Un retrait enlève aussi la ligne du
  registre `vela-extensions.txt`. Rien ne marche tant qu'aucune page n'est
  créée : le profil n'est connu qu'avec la première.
- L'état activé ou désactivé est gardé par le moteur, même après un retrait
  du dossier sans passer par lui : une extension réinstallée peut revenir
  désactivée. Une extension désactivée ne s'ouvre pas dans un onglet
  (`ERR_BLOCKED_BY_CLIENT`).
- Retirer Dark Reader a fait apparaître une fenêtre Chromium à part, hors de
  Vela (sans doute sa page de désinstallation) : à traiter si on le confirme.
- Essais : `ext-install:<lien ou id>`, `ext-off:<id>`, `ext-on:<id>`,
  `ext-remove:<id>`, `settings:extensions`. Prévoir des actions de remplissage
  entre elles : le chargement de l'extension prend une dizaine de secondes.

## Navigateur par défaut et liens venus de Windows

- `app/src/default_browser.rs` inscrit Vela parmi les navigateurs (registre,
  branche de l'utilisateur, sans droits d'administrateur) puis ouvre
  `ms-settings:defaultapps?registeredAppUser=Vela`. Windows ne laisse aucun
  programme se désigner lui-même : c'est à la personne de confirmer.
- `app/src/instance.rs` : une seule instance par dossier de données. Un
  second lancement (un lien cliqué ailleurs) donne son adresse au premier par
  un canal nommé, puis s'arrête. Seuls `http`, `https` et les fichiers HTML
  sont acceptés.
- Essais : `VELA_REGISTRY_TEST=1` inscrit sous `HKCU\Software\VelaTest` au lieu
  des vrais réglages ; l'action `make-default` joue le bouton.

## Clavier au retour sur la fenêtre

- Au retour (Alt+Tab, barre des tâches, fenêtre réduite), Windows donne le
  clavier à la fenêtre et non à la page, qui est une fenêtre enfant.
  `keyboard_back` le rend à la page si elle l'avait, ou si rien de l'interface
  ne l'attend (`returns_to_page`) ; un champ ouvert de Vela le garde.
- Essai : `bench/return_focus.py`, sur un bureau Windows à part.

## Mémoire

- La page montrée garde toute sa mémoire ; les autres sont passées en
  « mémoire basse » (`SetMemoryUsageTargetLevel`) dès qu'on les quitte.
- Après dix minutes sans être regardé, un onglet est mis en pause
  (`TrySuspend`) : ses scripts s'arrêtent, il repart dès qu'on y revient. Un
  onglet qui joue du son n'est jamais mis en pause. Réglage : Apparence ›
  Onglets en veille.
- Essais : `VELA_SLEEP_AFTER=20` (secondes) et `bench/memory_sleep.py`.

## Lecteur de la barre latérale et icônes d'espaces

- `app/src/media.js` est injecté dans chaque page (`AddScriptToExecuteOnDocumentCreated`,
  avant la première navigation), cadre principal seulement. Il enveloppe
  `navigator.mediaSession.setActionHandler` pour garder les gestionnaires de la
  page, écoute `play`, `pause`, `ended` et `emptied` en capture, et envoie
  `{ vela: "media", playing, title, artist, next, previous }` par
  `chrome.webview.postMessage` (au plus un message toutes les 250 ms, rien tant
  qu'aucun média n'a joué ; le titre est relu chaque seconde, car un morceau
  suivant ne déclenche aucun événement).
- Le moteur répond par `Event::Media`. Dans l'autre sens, `Cmd::Media` appelle
  `window.__velaMedia("toggle" | "next" | "previous")` et `Cmd::Mute` règle
  `SetIsMuted` (`ICoreWebView2_8`). Le son coupé est retenu par onglet.
- Limites : une page qui n'expose pas `mediaSession` n'a pas de « suivant »
  (« précédent » revient au début) ; les médias dans une iframe ne sont pas vus ;
  une vidéo muette en boucle (décor) est ignorée ; la pastille disparaît quand
  la page source navigue ailleurs, est fermée ou déchargée.
- Les espaces portent un glyphe Segoe Fluent (`SavedSpace.icon`, vide = celui de
  son rang, synchronisé par le compte). Le sélecteur (clic sur l'icône active ou
  clic droit) vit dans la barre latérale.
- Essais : `bench/media_test.html` avec `VELA_AUTOPLAY=1`, et les actions
  `media:toggle|next|previous|mute`, `space-add`, `space-icon:<rang|hex|glyphe>`,
  `space-picker`.

## Fenêtre privée

- `Ctrl+Maj+N` (ou « Nouvelle fenêtre privée » dans la barre de commande) :
  `app/src/private.rs` ouvre une seconde fenêtre gpui avec son propre moteur
  (`Engine::start(.., private = true)`) : un autre fil, un autre environnement
  WebView2, des pages créées en InPrivate
  (`CreateCoreWebView2ControllerWithOptions`, `SetIsInPrivateModeEnabled`).
- Le profil est un dossier temporaire `%TEMP%\vela-private-<pid>-<n>`, effacé à
  la fermeture ; un Vela fermé de force laisse le sien, balayé au lancement
  suivant (`purge_private_profiles`). Seul le bloqueur de publicité est chargé
  (aucune autre extension), pas d'enregistrement de mots de passe ni de remplissage.
- `Browser::private` coupe tout ce qui écrit : session, historique (ni lu, ni
  gardé), icônes sur le disque, réglages (`Settings::private`), compte et
  synchronisation, import, mise à jour, panneau Réglages (message à la place).
  Signe visible : pastille « Privé » avec cadenas dans la barre latérale, et
  « · Navigation privée » dans le titre de la fenêtre.
- Chaque fenêtre quitte seule : Vela s'arrête quand la dernière est fermée
  (`quit_when_closed`). Les liens venus de Windows vont à la fenêtre normale
  (le canal de la fenêtre privée n'a pas d'émetteur).
- Essais : action `private` dans `VELA_DEV_ACTIONS` ; la fenêtre privée rejoue
  `VELA_PRIVATE_ACTIONS` (mêmes actions) et non les actions de l'autre.

## Aperçu flottant et onglet ouvert derrière

Code : `app/src/browser/glance.rs` (interface), `app/src/engine.rs` (tri des
ouvertures, photographie, page seule), `app/src/click.js` (script injecté),
`PageFrame::set_only` dans `crates/vela-shell/src/frame.rs` (découpe arrondie).

- **Tri des ouvertures.** `click.js` signale à chaque appui de souris le geste
  en cours (bouton, touches tenues, position) ; le moteur garde le dernier par
  page (`Intent`), cadres compris (`FrameCreated`). Le menu contextuel natif
  (`ContextMenuRequested`) compte comme « à côté ». À `NewWindowRequested` :
  clic gauche ordinaire, sans Ctrl ni Maj, donne `Event::Glance` (aperçu) ;
  clic du milieu, Ctrl+clic, Maj+clic ou menu « Ouvrir dans un nouvel onglet »
  donnent `Event::NewTab` (onglet derrière). Une ouverture sans geste de
  l'utilisateur reste une fenêtre surgissante bloquée, comme avant.
- **Aperçu.** La page d'origine est photographiée (`Cmd::Snapshot`,
  `CapturePreview`), réduite, floutée et assombrie hors du fil de l'interface,
  puis peinte par gpui : pas de flou en direct, donc rien qui rame. Si la photo
  tarde (700 ms), un voile uni la remplace. `Cmd::Overlay` ne montre que la page
  de l'aperçu, dans un rectangle arrondi ; tout le reste est peint par gpui et
  reçoit la souris (un clic à côté referme). Échap arrive par le moteur
  (`Event::Escape`) quand la page a le clavier, par `on_key` sinon.
- La page de l'aperçu n'est **pas** un onglet tant qu'on ne l'a pas gardée
  (boutons « Ouvrir comme onglet » et « Garder dans un onglet, derrière ») :
  ni session, ni historique avant. Un lien qui ouvre encore ailleurs depuis
  l'aperçu, une page d'origine qui n'est pas l'onglet affiché, ou le plein
  écran donnent un onglet derrière, pas un second aperçu.
- **Onglet ouvert derrière** (`announce_tab`) : sa ligne se déplie et s'éclaire
  un instant dans la barre latérale ; barre masquée, une pastille glisse du
  bord gauche (« Ouvert dans un nouvel onglet », icône et titre, 2,6 s).
- Essais (`VELA_DEV_ACTIONS`) : `glance:<url>`, `glance-close`, `glance-expand`,
  `glance-background`, `background:<url>`. Un clic envoyé par le protocole
  DevTools passe par le même tri qu'un vrai clic ; une touche envoyée par ce
  protocole ne passe pas par `AcceleratorKeyPressed` (poster `WM_KEYDOWN` à la
  fenêtre `Chrome_WidgetWin_1` de la page pour essayer Échap).
## Téléchargements

- WebView2 a sa propre bulle de téléchargements, celle d'Edge. Le moteur la
  tient fermée (`add_DownloadStarting`, `SetHandled(true)`) : le fichier part
  sans question dans le dossier Téléchargements de Windows, et chaque
  téléchargement est raconté à l'interface (`Event::DownloadStarted`, puis
  `Event::DownloadProgress`, au plus huit fois par seconde). Pause, reprise et
  annulation repassent par le moteur (`Cmd::DownloadPause`…).
- `app/src/downloads.rs` : la liste (`downloads.json` dans le dossier de
  données, écrite à chaque début et à chaque fin, jamais pendant l'avancée),
  le débit lissé, les textes (tailles, durées, dates), et ce qui touche à
  Windows (ouvrir, montrer dans l'Explorateur, icône du type de fichier).
  `app/src/browser/downloads_view.rs` : le panneau (`Ctrl+J`, ou la flèche en
  bas de la barre latérale), l'anneau et la pastille de la barre latérale,
  les messages de début et de fin.
- Une fenêtre privée a sa liste, qui ne s'écrit nulle part
  (`Downloads::load(false)`) ; les fichiers, eux, restent.
- Un téléchargement encore en cours à la fermeture est perdu : il revient
  « interrompu » au lancement suivant, et « télécharger à nouveau » repart de
  zéro (la même adresse, rouverte dans un onglet derrière).
- Mines :
  - **Fermer la page arrête ses téléchargements** : les octets arrivent, mais
    le fichier reste en `.tmp` et plus aucun événement ne vient. Une page
    fermée pendant qu'un de ses fichiers arrive reste donc en coulisse, cachée
    et muette (`State::lingering`), jusqu'à la fin. C'est aussi le cas de
    l'onglet vide que laisse un lien de téléchargement ouvert dans un nouvel
    onglet : l'interface le referme tout de suite, le moteur le garde.
  - **Un programme (.exe) ne finit jamais** pour WebView2 : le fichier est
    complet sous son nom définitif, mais l'état reste « en cours » (il attend
    l'accord que donnait la bulle d'Edge). L'interface redemande l'état toutes
    les 700 ms (`Cmd::DownloadsPoll`), et un fichier vu complet sur le disque
    deux fois de suite est tenu pour terminé (`settle_downloads`).
  - **Une connexion coupée** : le moteur réessaie seul, et annonce chaque essai
    comme un téléchargement neuf vers le même fichier, sans rien dire de
    l'ancien. `follow_download` reconnaît le fichier et garde la même ligne.
  - Le panneau est posé sur une découpe du cadre natif de la page, comme les
    réglages : il n'apparaît qu'en fondu, sans bouger.
- Essais : `VELA_DOWNLOAD_DIR`, et les actions `downloads` (ouvre ou ferme le
  panneau), `downloads-search:<texte>`, `downloads-clear`, `download-pause`,
  `download-resume`, `download-cancel`, `download-retry`, `download-remove`
  (le plus récent à chaque fois). Servir des fichiers depuis un petit serveur
  local, dont un lent pour voir l'avancée.

## Rangement des onglets par sujet (1.0)

- `app/src/brain.rs` : le modèle (potion-multilingual-128M de Minish, licence
  MIT, réduit à 4 bits par valeur, 72 Mo). Il n'est pas dans le programme : il
  se télécharge une fois, sur accord, dans `brain\`, et son empreinte SHA-256
  est vérifiée avant tout usage. Il tourne sur le processeur ; rien n'est
  envoyé. La mémoire est rendue après une minute et demie de repos.
- `app/src/brain/tidy.rs` : le choix des groupes et de leurs noms, sans
  interface. Un groupe réunit au moins deux onglets et porte un nom sûr ; un
  onglet qui ne va nulle part reste seul, il n'y a pas de fourre-tout.
- `app/src/browser/tidy.rs` : le bouton, la proposition, le mode automatique,
  l'annulation. Les groupes sont des dossiers ordinaires ; ceux que le
  rangement a faits sont notés dans `tidy.json`. Un dossier renommé à la main
  ou un onglet sorti à la main n'est plus jamais touché.
- Mine : les seuils ont été réglés sur un jeu d'onglets (score 0,97) ; sur un
  jeu jamais vu, le score tombait à 0,68. Toujours mesurer sur des onglets
  qui n'ont pas servi au réglage, et ne pas promettre un tri exact.
- Essais : copier le modèle dans `<VELA_DATA_DIR>\brain\`, puis `tidy`,
  `tidy-yes`, `tidy-no`, `tidy-undo`, `tidy-mode:<n>`.

## Vue d'ensemble (1.0)

- `app/src/browser/overview.rs` : la page recule et les onglets de l'espace
  apparaissent autour d'elle, par groupes. `app/src/browser/thumbs.rs` : les
  miniatures, compressées, 16 Mo au plus en mémoire.
- Les miniatures sont des photographies rafraîchies, pas des pages en direct.
  Un onglet en veille n'est pas réveillé pour être photographié.
- Mine : la page est une fenêtre native, que gpui ne sait pas déplacer. Sa
  photographie est peinte par-dessus avant que le cadre ne soit caché, et
  s'efface après son retour ; sans cet ordre, une image vide passe.
- Essais : `overview`, `overview-type:`, `overview-key:`, `overview-space:`,
  `overview-open:`, `overview-close:`, `overview-scroll:`.

## Fenêtre sans page et style Horizon

- `app/src/browser/horizon.rs` : le fond quand aucune page n'est ouverte, et
  ses miniatures dans les réglages et l'accueil. Huit fonds, listés dans
  `settings::skies` : la planète en cinq couleurs, Éclipse, Chrome, Braise. Il joue quelques secondes, suit la souris, puis ne redessine plus
  rien. Il s'arrête si la fenêtre est réduite, si Windows coupe les animations
  ou si la carte graphique ne suit pas. Le dessin est dans
  `vendor/gpui/src/platform/windows/shaders.hlsl` (`horizon_fragment`).
- Ajouter un fond : une ligne `night_theme` dans `settings.rs` (trois couleurs
  suffisent pour les boutons et les panneaux). Une planète ne demande que ses
  neuf couleurs ; un autre dessin, un `Sky` et sa fonction dans le shader.
- Le fond et les couleurs vont ensemble tant que le thème est « assorti » ; un
  thème uni choisi par la personne ne bouge plus (`Settings::choose_backdrop`).
- `app/src/browser/look.rs` : les boutons et les panneaux de ces thèmes
  (`Theme::night`). Un groupe de choix est une seule capsule, avec une lueur
  qui glisse. Les autres thèmes gardent leur voile blanc.
- Mine : la lueur est le premier enfant du groupe. Pour faire défiler une liste
  jusqu'à un choix, passer par `look::nth`.
- Horizon n'est le thème de départ que d'un profil neuf (`Settings::first`).

## Remonter le temps

- `app/src/browser/past.rs` : une copie de la session par jour dans `past/`,
  14 gardées, écrites sur un fil à part. Elle dit le dernier état d'un jour :
  elle est écrite au premier changement du lendemain, ou au démarrage suivant.
  `app/src/browser/overview/past_view.rs` : la grille d'un autre jour.
- La copie vient de l'état en mémoire, pas de `session.json` : les épinglés
  d'un dossier n'y sont pas tous.
- Regarder ne change rien. Reprendre ajoute ce qui manque, sans fermer ni
  charger de page. Un espace supprimé revient avec un identifiant neuf : le
  compte garde la trace de l'ancien et l'effacerait encore.
- Une session perdue au démarrage est reprise de la dernière copie.
- Effacer l'historique efface aussi les copies de la période.
- Essais : `overview-past`, `overview-past-day:N`, `overview-past-take:N`,
  `overview-past-space:N`.

## Vidéo flottante (1.0)

- `app/src/pip.rs` (un fil à part, une demande après l'autre), `pip.js` (choisit
  la vidéo dans la page), `app/src/browser/pip_view.rs` (le lien avec les
  onglets). La petite fenêtre est celle du moteur.
- Une vidéo muette partie toute seule ne flotte jamais.
- Mine : la petite fenêtre est une fenêtre de premier niveau, que le moteur
  place lui-même sur l'écran. `VELA_DEV_BACKGROUND` ne la retient pas : tout
  essai doit tourner sur un bureau Windows invisible (`CreateDesktopW`).
- Essai : `float`.

## Captures de page (1.0)

- `app/src/capture.rs` (bloque : hors du fil de l'interface), `capture.js`,
  `app/src/browser/capture_view.rs`. L'image vient du moteur, par tranches
  recollées, puis va dans le presse-papiers et dans `Images\Vela`.
- Au-delà de 100 millions de pixels, la capture s'arrête là et le dit. Une
  page qui défile dans un cadre intérieur ne donne que sa partie visible.
- Essais : `VELA_CAPTURE_DIR` et `VELA_CLIPBOARD_FILE`, puis `capture`,
  `capture-full`, `capture-visible`, `capture-zone`, `capture-copy`,
  `capture-save`, `capture-close`.

## Retouches d'un site (1.0)

- « Tweaks » en anglais, `Ctrl+Maj+B`. `app/src/tweaks.rs` : le format et les
  contrôles, gardés par domaine dans `tweaks.json` ; `app/src/engine/tweaks.rs`
  pose `tweaks.js` dans un monde isolé de la page ;
  `app/src/browser/tweaks_panel.rs` : le panneau.
- La feuille de style est en place avant la première image. Une fenêtre privée
  lit les retouches et n'en écrit aucune.
- Mine : un élément sans nom ni contenu stable est désigné par sa position ;
  la retouche peut tomber à côté quand le site change.
- Essais : `tweaks`, `tweaks-pick`, `tweaks-hide:<sélecteur>`, `tweaks-undo`,
  `tweaks-off`, `tweaks-on`, `tweaks-clear`, `tweaks-close`.

## Recherche dans les pages lues (1.0)

- `app/src/recall.rs` (un seul fil tient la base), `recall/index.rs` (SQLite et
  FTS5), `recall/vault.rs` (chaque page de la base chiffrée en AES-256-XTS, clé
  dans `recall.key`, scellée par Windows pour la session), `recall/words.rs`
  (les mots, dans toutes les écritures), `app/src/browser/recall_view.rs`.
- Active par défaut, se coupe ou exclut un site dans les réglages. Une page
  n'entre qu'après quelques secondes de lecture. Jamais de fenêtre privée, de
  page de connexion, ni des sites sensibles connus (liste forcément incomplète).
- Ce que l'historique oublie est oublié ici aussi, et vraiment retiré du
  fichier (`secure_delete`, pas de journal WAL).
- Quand le modèle du rangement est là, la recherche s'en sert aussi pour le
  sens ; l'ordre des résultats reste approximatif.
- Essais : `VELA_RECALL_LOCAL=1` pour des pages locales, puis `recall-on`,
  `recall-off`, `recall-wipe`, `recall-exclude:<site>`, `recall-info`,
  `history-search:<texte>`.

## Arrivée d'Arc et règles de liens (1.0)

- `app/src/import_arc.rs` lit `StorableSidebar.json` ou l'export `.md` d'Arc.
  Aucun des deux n'a de description officielle : ce qui ne se comprend pas est
  compté comme laissé de côté, jamais une erreur. Un deuxième import ne double
  rien. `app/src/browser/arc_import.rs` : l'interface.
- `app/src/link_rules.rs` et `app/src/browser/rules_view.rs` : « les liens de
  ce site s'ouvrent dans cet espace ». La première règle qui correspond
  l'emporte ; naviguer dans un onglet déjà ouvert n'en applique aucune.
- 1.0.2, d'après les lecteurs de Zen, Ardia, Blanc et Helium : un élément qui
  nomme son parent sans être cité par aucune liste est repris, à la fin de son
  dossier ; le contenu qui suit l'étiquette `littleBrowser` (Little Arc) est
  passé ; si la barre figure deux fois, la copie la plus complète est lue
  d'abord et l'autre n'ajoute que ce qui manque ; `currentURL` sert quand
  `savedURL` est vide.
- Pas encore vérifié sur un vrai fichier d'Arc, seulement sur des fichiers
  fabriqués d'après les projets publics qui les lisent.
- Essais : `import-file:`, `link:<adresse>`, `rule-to:`, `rule-remove:`,
  `settings:links`.

## Tour de bienvenue (1.0)

- `app/src/tour.rs` : les étapes et la règle de lancement (`tour.json`) ;
  `app/src/browser/tour_view.rs` et `tour_art.rs` : la carte et ses dessins.
- Il démarre seul au tout premier lancement, jamais sur un profil qui existait
  déjà : la fenêtre des nouveautés le propose. Il se relance depuis Réglages >
  À propos.
- Essais : `tour`, `tour:step:<étape>`, `tour:next`, `tour:back`, `tour:skip`,
  `tour:done`, `tour:all`.
