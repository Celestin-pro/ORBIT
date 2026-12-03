# Protocole vidéo ORBIT (OVP) – version 1

Remplace MPEG-TS sur UDP/SRT entre le PC fixe et le PC portable.
Objectif : tenir un flux 1080p60 sur un Wi-Fi qui perd des paquets, comme Moonlight.

Constat terrain qui motive ce protocole (24/11) : en UDP brut sur Wi-Fi, 1080p 20 Mbps, une image
(~41 Ko) part en rafale de ~30 paquets ; la borne Wi-Fi en jette une partie et **un seul paquet
perdu abîme toute l'image** → 15 à 25 images/s exploitables sur 60.

Trois mécanismes répondent à ce constat :
1. **Pacing** : les paquets d'une image sont étalés dans le temps au lieu de partir en rafale.
2. **FEC Reed-Solomon** par image : des paquets de parité permettent de reconstruire les paquets
   perdus sans aller-retour réseau.
3. **Canal retour** : le portable rapporte ses statistiques et demande une image clé quand une
   image est irrécupérable.

---

## Vue d'ensemble

```
PC FIXE                                              PC PORTABLE
orbit-sender                                         orbit-player
  moteur intégré : DXGI → NV12 (GPU) → NVENC           ▲
  (ou ffmpeg CLI : ddagrab + nvenc, Annex B stdout)    │ OrbitProtocolSource
   │ FEC + pacing ── UDP 5000 : paquets "OV" ─────────► réassemblage + FEC ─► décodeur D3D11VA
   ▲                                                   │
   └──────── UDP 5003 : paquets "OF" (retour) ◄────────┘
```

- Par défaut (`--engine integrated`), `orbit-sender` capture l'écran (DXGI Desktop Duplication),
  convertit en NV12 avec le processeur vidéo D3D11 et encode avec NVENC (libavcodec, DLL LGPL),
  le tout sur le GPU. `--engine ffmpeg` garde l'ancien moteur : ffmpeg CLI dont on lit le flux
  brut. Le protocole est le même dans les deux cas.
- Le portable **écoute** sur 5000 ; le fixe envoie. Le portable envoie son retour sur fixe:5003.
- Les deux côtés n'acceptent que l'IP de l'autre (`--client` / `--host`).

Le code du protocole vit dans la crate **`orbit-protocol`** (Rust pur, sans dépendance Windows,
entièrement testable), utilisée par `orbit-sender` et par `orbit-player`.

---

## Découpage d'une image

Une **image** = une unité d'accès H.264/HEVC complète (Annex B, avec ses codes de démarrage),
y compris SPS/PPS(/VPS) quand ils précèdent une image clé.

**Image clé = point d'entrée du flux** : une image IDR/IRAP, ou une image qui porte un SEI
« recovery point » (début d'une vague de rafraîchissement intra NVENC, `-intra-refresh 1`).
Le sender insère les derniers SPS/PPS(/VPS) devant un tel point de reprise s'il n'en a pas :
toute image clé permet donc de démarrer le décodeur. Après un point de reprise, FFmpeg
n'affiche une image propre qu'une fois la vague terminée (décodeur neuf) ; sur un décodeur déjà
lancé, la zone abîmée se répare au fil de la vague.

1. `n = ceil(frame_len / SHARD_SIZE_MAX)` fragments de données au total.
2. Parité d'un bloc de `d` fragments de données :
   - `fec_percent = 0` → **aucune parité** (`parity_shards = 0`, Reed-Solomon n'est pas appelé) ;
   - sinon `parity = max(fec_min_parity, ceil(d × fec_percent / 100))`, plancher
     `fec_min_parity` = 2 par défaut (une image de 2 Ko n'aurait sinon qu'un fragment de parité).
3. `d_max` = plus grand `d ≤ MAX_DATA_SHARDS` tel que `d + parity(d) ≤ 255` (limite de GF(2^8)) ;
   182 à 40 %, 127 à 100 %.
4. L'image est découpée en `block_count = ceil(n / d_max)` **blocs FEC** (au plus 255) ; chaque
   bloc reçoit `ceil(frame_len / block_count)` octets, le dernier le reste. Le récepteur
   **concatène les blocs dans l'ordre** de `block_index` ; la somme des `block_len` vaut `frame_len`.
5. Dans un bloc de `block_len` octets : `data_shards = ceil(block_len / SHARD_SIZE_MAX)`,
   `shard_size = ceil(block_len / data_shards)` (même taille dans tout le bloc, donc les petites
   images ont de petits fragments) ; le dernier fragment de données est complété par des zéros.
6. Ordre d'émission : bloc par bloc, fragments de données puis de parité.

**Code Reed-Solomon (fait partie du format)** : corps GF(2^8) de polynôme 0x11D, matrice de
Vandermonde `(d+p) × d` rendue systématique (multipliée par l'inverse de son carré supérieur,
construction Backblaze), implémentée par la crate `reed-solomon-erasure` 6.0. La première ligne
de parité est le XOR des données. Un vecteur de référence figé est testé dans `fec.rs`.

Constantes v1 :

| Constante | Valeur | Raison |
|---|---|---|
| `SHARD_SIZE_MAX` | 1200 octets | 28 (IP+UDP) + 32 (en-tête) + 1200 = 1260 < MTU 1280 (Tailscale, VPN) |
| `MAX_DATA_SHARDS` | 200 | laisse de la place à la parité sous 255 |
| `fec_percent` | 20 % par défaut (option, 0 à 100) | réglable selon le réseau |
| `fec_min_parity` | 2 par défaut (option) | plancher de parité par bloc quand `fec_percent > 0` |
| `MAX_FRAME_LEN` | 16 Mio | au-delà, le paquet est rejeté (aucune allocation sur des valeurs hostiles) |

Une image clé 1080p de ~200 Ko = ~170 fragments → 1 bloc ; une image clé 4K → plusieurs blocs.

---

## Paquet vidéo `"OV"` (fixe → portable, UDP 5000)

Little-endian, en-tête de **32 octets**, puis `shard_size` octets de charge utile.

| Offset | Taille | Champ | Description |
|---|---|---|---|
| 0 | 2 | magic | `b"OV"` |
| 2 | 1 | version | `1` |
| 3 | 1 | flags | bit0 = image clé, bit1 = fragment de parité, bits 2-7 = 0 |
| 4 | 4 | frame_id | u32, +1 par image, rebouclage géré (comparaison modulo 2^32) |
| 8 | 1 | block_index | u8, index du bloc FEC dans l'image |
| 9 | 1 | block_count | u8, nombre de blocs de l'image |
| 10 | 1 | shard_index | u8, 0..data_shards-1 = données, data_shards.. = parité |
| 11 | 1 | data_shards | u8, fragments de données de CE bloc |
| 12 | 1 | parity_shards | u8, fragments de parité de CE bloc |
| 13 | 1 | codec | 1 = H.264, 2 = HEVC |
| 14 | 2 | shard_size | u16, taille de la charge utile de chaque fragment de ce bloc |
| 16 | 4 | block_len | u32, octets utiles de ce bloc (pour retirer le bourrage) |
| 20 | 4 | frame_len | u32, octets utiles de l'image entière |
| 24 | 8 | send_ts_us | u64, horloge monotone du fixe (µs) à l'arrivée de l'image depuis l'encodeur |

Règles :
- Tous les fragments d'un bloc ont les mêmes `frame_id`, `block_index`, `block_count`,
  `data_shards`, `parity_shards`, `shard_size`, `block_len`, `frame_len`, `codec`, `flags` (hors bit1).
- Un paquet dont un champ est incohérent (tailles, index hors bornes) est **rejeté et compté**,
  jamais une panique : ces octets viennent du réseau. Vérifications : magic, version, bits de
  flags réservés, codec, `block_index < block_count`, `1 ≤ data_shards`,
  `data_shards + parity_shards ≤ 255`, `shard_index < data_shards + parity_shards`, bit1 égal à
  `shard_index ≥ data_shards`, `1 ≤ shard_size ≤ 1200`, longueur de charge = `shard_size`,
  `1 ≤ block_len ≤ data_shards × shard_size`, `block_len ≤ frame_len ≤ MAX_FRAME_LEN`, et
  cohérence avec les fragments déjà reçus du même bloc et de la même image (`send_ts_us` compris).

---

## Paquet retour `"OF"` (portable → fixe, UDP 5003)

En-tête commun : `magic b"OF"` (2), `version` u8 = 1, `type` u8, `seq` u32.

| type | Nom | Charge utile | Fréquence |
|---|---|---|---|
| 1 | HELLO | aucune | toutes les 500 ms tant que la session vit (le sender arrête d'envoyer après 3 s sans HELLO ni STATS) |
| 2 | STATS | `last_frame_id` u32, `frames_ok` u32, `frames_fec_recovered` u32, `frames_lost` u32, `shards_received` u32, `shards_lost` u32, `jitter_us` u32 (compteurs depuis le dernier STATS ; `jitter_us` est la valeur courante) | toutes les 250 ms |
| 3 | KEYFRAME_REQUEST | `lost_frame_id` u32 | à chaque image irrécupérable, au plus 1 toutes les 200 ms |

`jitter_us` : gigue RFC 3550 (`J += (|D| − J) / 16`), où `D` est la variation, d'une image à
la suivante, de `arrivée du premier fragment − send_ts_us`. Les deux horloges n'ont pas à être
synchronisées : seule la variation compte.

`shards_lost` est estimé sur les blocs dont au moins un fragment est arrivé (pour une image
dont rien n'est arrivé, le nombre de fragments est inconnu).

**Démarrage du sender** : il n'envoie rien tant qu'il n'a pas reçu un premier HELLO ou STATS de
`--client` (ffmpeg tourne et son flux est lu, mais jeté). Il se met en pause après 3 s sans
retour, et reprend au premier HELLO **à partir de la prochaine image clé**.

Côté sender v1 (ffmpeg en ligne de commande) : une demande d'image clé ne peut pas être
transmise à ffmpeg. Elle est **journalisée et comptée**. En NVENC, le flux est encodé par
défaut en **rafraîchissement intra** : un point de reprise toutes les
`--intra-refresh-period-s` (0,5 s), plus une IDR de secours toutes les
`--safety-idr-interval-s` (10 s). Avec `--no-intra-refresh` (ou un autre encodeur) : image
clé périodique (`--keyframe-interval-s`, 1 s par défaut). Quand le sender encodera lui-même (NVENC),
la demande forcera une image clé immédiate.

---

## Pacing (sender)

- Les fragments d'une image (données puis parité, blocs dans l'ordre) sont envoyés avec un
  **débit plafonné** : `rate = max(pacing_factor × bitrate, frame_bytes / (0.75 × frame_interval))`,
  `pacing_factor` = 1.5 par défaut.
- Envoi en **micro-rafales** de `burst` paquets (4 par défaut) séparées par l'attente calculée,
  avec un timer haute résolution (`CreateWaitableTimerExW` + `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`,
  repli sur une attente active courte en dessous de 200 µs).
- Si l'image suivante arrive avant la fin de l'envoi : terminer l'image en cours sans pacing
  (ne jamais accumuler de retard), compter l'événement.
- Option `--no-pacing` pour comparer.

---

## Réassemblage (player, `OrbitProtocolSource`)

- Un tampon par `frame_id` en cours, au plus 8 images : une image à 8 `frame_id` ou plus de la
  plus récente reçue est déclarée perdue sans attendre le délai.
- État de départ : **attente d'une image clé** (le décodeur ne peut pas démarrer sans SPS/PPS) ;
  les images non clés complètes reçues avant sont jetées. Même chose après une resynchronisation
  (`frame_id` à plus de 64 de l'attendu : émetteur redémarré).
- Dès qu'un bloc a `data_shards` fragments reçus (données ou parité), il est **reconstruit**
  (Reed-Solomon) ; l'image est livrée au décodeur quand tous ses blocs le sont.
- **Délai d'attente** : une image incomplète est déclarée perdue si une image plus récente est
  complète **et** si `frame_lost_timeout_ms` (défaut 20 ms) s'est écoulé depuis son premier fragment
  (si aucun de ses fragments n'est arrivé : depuis le premier fragment de l'image suivante).
- Images livrées **dans l'ordre** des `frame_id` ; une image arrivée après une plus récente déjà
  livrée est jetée (comptée « en retard »).
- Après une image perdue, politique `--on-loss` :
  - `freeze` (défaut) : ne plus livrer que des images clés jusqu'à la prochaine image clé
    (pas d'artefacts, image figée) + KEYFRAME_REQUEST ;
  - `show` : continuer à livrer (artefacts possibles jusqu'à la prochaine image clé).
- Jeux de paramètres (SPS/PPS/VPS) : extraits de la première image clé (Annex B) et passés au
  décodeur via `VideoSource::configure`, comme le fait déjà `LavfSource`.
- **Réception sous Windows** : lire le socket dans un thread dédié, en `recv_from` **bloquant
  sans délai** (pas de `SO_RCVTIMEO`) et avec un tampon de réception de 8 Mo. Un `recv_from` qui
  expire peut perdre le datagramme qui arrive au même instant (Winsock : « socket in an
  indeterminate state ») : mesuré en boucle locale, ~1 fragment perdu par seconde, souvent le
  premier d'une image ; zéro perte après correction.
- Statistiques exposées à l'overlay F3 : images ok / récupérées par FEC / perdues / en retard,
  fragments perdus, gigue, débit, demandes d'image clé envoyées.

---

## Interfaces en ligne de commande

### orbit-sender (PC fixe)
```
orbit-sender --client <IP portable>
             [--port 5000] [--feedback-port 5003]
             [--codec h264|hevc] [--fps 60] [--bitrate-mbps 12]
             [--scale 1920x1080 | --scale native]
             [--keyframe-interval-s 1] [--fec-percent 20] [--fec-min-parity 2]
             [--no-intra-refresh] [--intra-refresh-period-s 0.5] [--safety-idr-interval-s 10]
             [--engine integrated|ffmpeg]   défaut integrated (DXGI + NVENC, sans ffmpeg.exe)
             [--display 0]                  écran capturé (moteur intégré ; liste au démarrage)
             [--no-cursor]                  ne pas dessiner le pointeur (moteur intégré)
             [--no-adaptive-bitrate]        débit fixe (moteur intégré)
             [--split silence|aud] [--split-silence-us 1000]   (moteur ffmpeg)
             [--pacing-factor 1.5] [--burst 4] [--no-pacing]
             [--source desktop|test]        (moteur ffmpeg) test = mire testsrc2
             [--encoder nvenc|qsv|mf|openh264]   (moteur ffmpeg pour qsv/mf/openh264)
             [--ffmpeg <chemin>]            (moteur ffmpeg)
             [--simulate-loss <pct>] [--seed 1]  jette volontairement des paquets à l'envoi (tests FEC)
             [--no-feedback-wait]           envoyer sans attendre de HELLO (tests sans retour)
             [--duration-s <s>]             arrêt automatique (mesures comparatives)
```
Résumé dans le journal chaque seconde : images envoyées, débit sur le fil, paquets de parité,
étalement réel de chaque image (premier → dernier `send_to`) comparé à la cible, retard de réveil
du timer, débordements (image terminée sans pacing), et les STATS reçues du portable.

**Moteur intégré** (`--engine integrated`, défaut, Windows) :
- capture : `IDXGIOutputDuplication` sur l'écran `--display`, device D3D11 créé sur le GPU de
  cet écran (priorité GPU maximale si Windows l'accepte). L'image capturée est copiée (GPU →
  GPU) dans une texture à nous ; le pointeur de la souris, que DXGI fournit à part, est dessiné
  par-dessus dans une seconde texture (`--no-cursor` pour s'en passer) ;
- conversion : `ID3D11VideoProcessor`, BGRA → NV12 BT.709 plage limitée, mise à l'échelle vers
  `--scale` (gratuite pour le CPU, contrairement au `hwdownload,scale` du moteur ffmpeg) ;
- encodage : `h264_nvenc` / `hevc_nvenc` de libavcodec sur un pool de textures NV12 du même
  device, mêmes réglages que ci-dessous (p1, ull, CBR, tampon de 2 images, AUD, rafraîchissement
  intra) ; chaque paquet sorti est une image complète, sans découpage Annex B ;
- cadence : une image nouvelle est encodée tout de suite si la précédente date d'au moins 80 %
  de l'intervalle, sinon à l'échéance ; un écran figé est réencodé à `--fps` (le rafraîchissement
  intra progresse et le portable ne voit pas de coupure) ;
- image clé à la demande : KEYFRAME_REQUEST du portable, ou reprise de l'envoi (premier HELLO,
  retour revenu) → IDR sur l'image suivante (au plus une toutes les 250 ms), plus l'IDR de
  secours toutes les `--safety-idr-interval-s` ;
- débit adaptatif (sauf `--no-adaptive-bitrate`) : chaque seconde, d'après les STATS reçues.
  Image perdue ou plus de 5 % de fragments perdus → débit × 0,75 (au plus toutes les 2 s,
  plancher max(25 %, 2 Mbit/s)) ; 5 secondes propres d'affilée (< 0,5 % de pertes) → + 5 % du
  plafond, au plus toutes les 10 s, jusqu'à `--bitrate-mbps`. Chaque changement coûte une IDR
  (FFmpeg réinitialise NVENC), d'où ces espacements.

Le résumé par seconde gagne une partie « moteur » : images capturées, encodées, répétées
(écran figé), IDR forcées, relances de la capture, temps d'encodage, délai capture → encodé,
et le débit d'encodage courant.

**Moteur ffmpeg** (`--engine ffmpeg`). Commande lancée (source desktop, H.264) :
`ffmpeg -hide_banner -loglevel warning -f lavfi -i ddagrab=framerate=<fps> [-vf hwdownload,format=bgra,scale=W:H,format=nv12]
 -c:v h264_nvenc -preset p1 -tune ull -zerolatency 1 -delay 0 -bf 0 -rc cbr -b:v <B>M -maxrate <B>M
 -bufsize <2 images> -forced-idr 1 -aud 1 -intra-refresh 1 -g <fps × intra_refresh_period>
 -force_key_frames expr:gte(t,n_forced*<safety_idr_interval>) -flush_packets 1 -f h264 -`
(avec `--no-intra-refresh` : ni `-intra-refresh` ni `-force_key_frames`, et `-g <fps × keyframe_interval>`)
(HEVC : `hevc_nvenc` et `-f hevc`). Les délimiteurs d'unité d'accès (`-aud 1`, NAL type 9 en H.264,
35 en HEVC) servent à découper les images dans le flux stdout. Pour les encodeurs sans option
`-aud` (`libopenh264`, `*_mf`, utilisés par `--source test` quand NVENC manque), le filtre
`-bsf:v h264_metadata=aud=insert` (`hevc_metadata` en HEVC, LGPL) les ajoute.

**Découpage et latence** : en Annex B, la fin d'une image n'est connue qu'à l'arrivée de l'AUD
suivant, soit une image de retard. Par défaut (`--split silence`), le sender émet l'image dès que
ffmpeg n'a rien écrit depuis `--split-silence-us` (1 ms) si elle contient déjà une tranche ; l'AUD
suivant confirme la coupure (sinon l'erreur est comptée et journalisée). `--split aud` attend
l'AUD suivant (mode sûr, une image de latence en plus).

### recv_stats (PC portable, exemple de `orbit-protocol`)
Récepteur de mesure, sans décodage :
```
cargo run -p orbit-protocol --example recv_stats --release -- --host <IP fixe>
    [--port 5000] [--feedback-port 5003] [--on-loss freeze|show] [--frame-lost-timeout-ms 20]
    [--simulate-loss <pct>] [--seed 1] [--dump <fichier.h264>] [--trace-losses] [--duration-s <s>]
```
Il envoie HELLO / STATS / KEYFRAME_REQUEST comme le fera le player, et écrit chaque seconde les
images ok / récupérées / perdues, le taux de fragments perdus, l'**étalement à l'arrivée**
(premier fragment → image complète : quelques centaines de µs en rafale, proche de la cible avec
pacing) et la gigue. `--trace-losses` liste les fragments manquants de chaque image récupérée ou
perdue (des indices consécutifs = pertes en rafale). `--dump` écrit les images livrées (Annex B),
lisibles par `ffplay`.

### orbit-player (PC portable) – ajouts
```
--transport orbit            (en plus de udp et srt)
--feedback-port 5003
--on-loss freeze|show        (défaut freeze)
--frame-lost-timeout-ms 20
--simulate-loss <pct>        jette volontairement des paquets à la réception (tests)
```
Implémenté par `src/video/orbit_source.rs` (`OrbitProtocolSource`, derrière le trait
`VideoSource`). La résolution annoncée au décodeur est lue dans le SPS de la première image
clé (`orbit_protocol::sps`). Le player envoie HELLO, STATS et KEYFRAME_REQUEST exactement
comme `recv_stats`.

---

## Ports et pare-feu

| Port | Sens | Règle à ajouter |
|---|---|---|
| UDP 5000 | fixe → portable | déjà ouverte sur le portable |
| UDP 5003 | portable → fixe | **nouvelle** règle entrante sur le fixe (agent `host_setup.ps1`) |

---

## Évolutions prévues (hors v1)

- Fait (moteur intégré) : capture DXGI + NVENC, images clés à la demande, débit adaptatif.
  Reste : invalidation de références (NVENC `nvEncInvalidateRefFrames`, plus légère qu'une IDR),
  changement de débit sans IDR (API NVENC directe), son intégré.
- Chiffrement (ChaCha20-Poly1305) avec une clé de session fournie par l'agent.
