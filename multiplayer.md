# Multijoueur (basecamp) — spécification minimale

Deux joueurs : un **hôte** et un **invité**. L'hôte possède la partie (dossier de jeu, déploiements,
état du monde). L'invité n'a rien à sauvegarder : il reçoit de l'hôte ce qu'il doit afficher.

## Réseau

Tout passe par un relay (`oc_relay`), port **7100** par défaut :

- **Local** : le basecamp hôte démarre un relay dans son propre process (`0.0.0.0:7100`).
  L'invité se connecte à `<ip de l'hôte>:7100`.
- **Relay** : relay public, adresse par défaut `oc.bux.fr` (port 7100 si absent).

Les adresses acceptent un nom d'hôte (résolu par DNS) avec ou sans port : `oc.bux.fr`,
`oc.bux.fr:7100`, `192.168.1.10`.

Deux rooms sur le relay :

1. **Lobby** : créée par le basecamp hôte (code donné par le relay), rejointe par le basecamp invité.
   Sert à échanger escouades disponibles, choix et démarrage des batailles.
2. **Bataille** : créée par `oc_world_server --relay <adresse> --room <code>`, avec un code choisi
   par le basecamp hôte puis transmis à l'invité par le lobby. Les deux `oc_battle_gui` la
   rejoignent (`relay <adresse> <code>`).

L'invité doit avoir le mod et la carte en local (mêmes dossiers `mods`, `maps`, `battles`). Les
fichiers dérivés (régions, intérieurs, contour des soldats) sont générés localement par son
`oc_battle_gui` à la réception de la configuration de jeu.

## Pages

```
Home > Multiplayer ─┬─ Host game ─► Multiplayer squads ⇄ Multiplayer battle
                    └─ Join game ─► Multiplayer squads ⇄ Multiplayer battle
```

### Multiplayer

Deux boutons : `Host game`, `Join game`.

### Host game

| Champ                         | Valeurs                          | Défaut      |
|-------------------------------|----------------------------------|-------------|
| Réseau                        | `Local` / `Relay`                | `Local`     |
| Adresse du relay (si Relay)   | `hôte[:port]`                    | `oc.bux.fr` |
| Mode                          | `Battle` / `Campaign`            | `Battle`    |
| Scénario (si Battle)          | scénarios des batailles du mod   | aucun       |
| Camp de l'hôte                | `A` / `B` (noms du mod)          | `A`         |

- `Campaign` affiche « Not implemented yet » et `Host` reste désactivé.
- `Host` (scénario choisi) : crée la partie (comme en solo), démarre le relay local (mode Local),
  ouvre le lobby, puis passe à **Multiplayer squads**.

### Join game

| Champ             | Valeurs            | Défaut                                  |
|-------------------|--------------------|-----------------------------------------|
| Réseau            | `Local` / `Relay`  | `Local`                                 |
| Adresse du relay  | `hôte[:port]`      | `127.0.0.1` (Local), `oc.bux.fr` (Relay) |
| Code              | texte              | vide                                    |

`Join` rejoint le lobby, puis passe à **Multiplayer squads**. En cas d'échec (relay injoignable,
code inconnu, partie pleine), le message s'affiche sur la page.

Le camp de l'invité est attribué par l'hôte : le camp libre.

### Multiplayer squads

Même écran que le choix d'escouades solo (liste des escouades disponibles, emplacements, carte,
morts), chacun pour son camp.

- **Hôte** : affiche le code du lobby (et en Local les adresses IP de la machine), l'état de
  l'invité (`Waiting for a player`, `Player choosing squads`, `Player ready`). Le bouton
  `Start battle` / `Continue battle` n'est actif que quand l'invité est prêt et que l'hôte a au
  moins une escouade. `Leave` ferme le lobby.
- **Invité** : attend l'état du lobby, choisit ses escouades puis clique sur `Ready` (repasse en
  choix avec `Not ready`). `Leave` quitte le lobby.
- Partie terminée (drapeaux) : `Battle finished`, plus de bouton de démarrage.

### Multiplayer battle

- **Hôte** : démarre `oc_world_server` (relay, room de bataille) puis son `oc_battle_gui`, et envoie
  le code de bataille à l'invité. Quand son `oc_battle_gui` se ferme, le serveur est arrêté. Si la
  bataille est allée à son terme (état du monde écrit), la partie est mise à jour (morts,
  déploiements, zones), puis l'hôte renvoie l'état du lobby à l'invité.
- **Invité** : démarre son `oc_battle_gui` sur la room de bataille et attend qu'il se ferme.

Fin du déploiement : le combat ne commence que quand **les deux joueurs** ont cliqué sur `Fight`.
Le premier clic est enregistré par le serveur et le bouton `Fight` clignote chez les deux joueurs
jusqu'au clic de l'autre. Si l'adversaire n'est pas (ou plus) connecté, le combat commence
immédiatement (comme contre l'IA).

Les deux joueurs reviennent sur **Multiplayer squads** pour continuer la bataille.

## Hors périmètre

- Mode Campaign.
- Plus de deux joueurs (un deuxième invité est refusé).
- Navigateur de parties, chat, mémorisation des derniers champs saisis.
- IA en multijoueur (aucune IA ne joue).
