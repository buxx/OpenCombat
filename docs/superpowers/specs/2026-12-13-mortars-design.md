# Mortiers — design

## Intention

Ajouter les mortiers d'infanterie aux armes portées par les Individuals. Une escouade avec un
mortier peut frapper des ennemis visibles de loin, au-delà de ses armes légères, et par-dessus les
obstacles (tir indirect). Le mortier est une arme d'équipe : un tireur et un assistant qui porte
les munitions.

## Objectifs

- Une catégorie d'arme `Mortar` définie dans le mod (`weapons.ron`), utilisable dans `squads.ron`.
- Temps d'installation avant le premier tir ; puis cycle visée / tir / rechargement (temps courts).
- L'escouade utilise son mortier dès qu'un de ses membres voit un ennemi à portée, même loin.
- Un assistant vivant, proche du tireur et portant des bombes est nécessaire pour recharger.
- Ordre de tir (Engage / Suppress) d'une escouade avec mortier : LOV orange, rouge à partir
  d'une opacité de 1.0. Rouge = le tir part quand même, mais il est moins précis.
- Mortiers du mod std1 : 8 cm Granatwerfer 34 (Axe), M2 60 mm (US), ML 2-inch (UK).
  Illustrations, escouades et déploiements dans les batailles existantes.

## Non-objectifs

- Pas de balistique physique de la bombe (pas de collision en vol).
- Pas de transfert de munitions entre escouades, ni de ramassage d'arme sur un mort.
- Pas de réglage manuel du tir par le joueur (correction, salves).
- Pas de déploiement d'autres armes d'équipe (HMG sur trépied), même si `setup` le permettra.

## Anti-objectifs

- Un mortier qui tire à bout portant comme un fusil (portée minimale obligatoire).
- Un mortier sans assistant qui garde une cadence normale.
- Dupliquer la mécanique d'explosion : on réutilise `SpawnExplosion` et `shells.ron`.

## Approches envisagées

1. **Projectile balistique** (nouveau type dans `oc_projectile`, trajectoire en Z) : réaliste,
   visible en vol, mais coûteux (physique, réseau, rendu) pour un gain faible à l'échelle du jeu.
2. **Explosion programmée** (comme l'appui `Support`, `runner/support.rs`) : on programme
   `Update::SpawnExplosion` au point d'impact après le temps de vol. Simple, réutilise l'existant.
   **Retenue.**
3. **Mortier comme appui hors carte** (ajouter un type dans `support.ron`) : pas d'Individual
   porteur, ne répond pas à la demande (arme portée, assistant, installation).

Données de l'arme : champs optionnels sur `Gun` (`setup`, `min_range`) plutôt qu'une structure
propre au mortier, pour garder « mêmes données pour chaque catégorie » (`WeaponKind<G>`) et pouvoir
réutiliser `setup` plus tard.

## Le design

### Mod (`oc_mod`)

- `WeaponKind::Mortar(G)`, `WeaponType::Mortar` ("Mortar"). `is_anti_tank()` → false.
- `Gun` : `#[serde(default)] setup: Option<Seconds>`, `#[serde(default)] min_range: Option<Meters>`.
  Accesseurs `Weapon::setup(&WorldConfig)` (divisé par la vitesse du monde, comme `reload`/`aim`)
  et `Weapon::in_range` qui tient compte de `min_range`.
- Munitions : `Warhead` (déjà existant) pointant un obus HE de `shells.ron`. Chargeur de
  capacité 1 (une bombe).
- `squad.rs` : `Weapons.support: Option<String>` (`#[serde(default)]`).
- Validation au chargement : une arme référencée dans `support` doit être un `Mortar`.

### Individual (`oc_individual`)

- `Weapons.support: Option<Weapon>`, `WeaponKind::Support` (dans `get`/`get_mut`), poids compté
  dans `compute_carried`.
- `Weapon.deployed: bool` (installé). Remis à `false` dès que le porteur se déplace
  (Walk / Run / Crawl).
- `HandsGesture::SettingUp(Progress)` : installation en cours (libellé HUD « Setting up »).
- `Intent::Mortar(WorldVec2)` et `Behavior::Mortar(WorldVec2)` : tirer au mortier sur une position.

### Assistant

- Déduit, sans donnée supplémentaire : membre vivant (et apte) de l'escouade, autre que le tireur,
  portant au moins un chargeur compatible avec le mortier.
- **Il rejoint automatiquement le tireur** : dans la distribution d'escouade (`distribute.rs`),
  quand le tireur a l'intention `Mortar` (ou est installé), l'assistant reçoit un ordre de
  déplacement vers une place à côté du tireur (≈ 2 m derrière lui), en rampant si l'escouade est
  menacée (`threatened`). Puis il reste là (Defend / Hide face à la cible).
- Il est « disponible » s'il est à moins de `MORTAR_ASSISTANT_DISTANCE` (3 m) du tireur.
- Rechargement : si le mortier est vide, le tireur prend une bombe dans les chargeurs de
  l'assistant disponible (puis dans les siens s'il en porte). Sans assistant disponible et sans
  bombe sur lui, il ne peut pas recharger.

### Décision (`oc_world_server`)

- Visibilité d'escouade : union des ennemis visibles par les membres de l'escouade.
- Si le tireur a un mortier chargeable, et qu'un ennemi visible par l'escouade est dans
  `[min_range, range]` depuis le tireur, il prend l'intention `Mortar(position de l'ennemi)`.
  Valable en posture Idle / Defend / Hide (pas pendant un déplacement ordonné), et sur ordre
  Engage / Suppress du joueur.
- Cycle : si non installé → `SettingUp` (durée `setup`) → `deployed = true` ; puis `Aiming`
  (`aim`) → tir → `Reloading` (`reload`, depuis l'assistant). Un déplacement interrompt et annule
  l'installation.
- Le tireur n'utilise pas son arme principale tant qu'il sert le mortier.

### Tir

- Point d'impact = cible + dispersion aléatoire dans un disque de rayon :
  `inaccuracy × distance × facteur d'expérience` + `MORTAR_SCATTER_OPACITY_METERS × opacité`,
  où l'opacité est celle de la ligne de vue observateur → cible (bornée à un maximum, ex. 2.0).
  C'est ce qui rend le tir « rouge » moins précis.
- Délai d'impact = distance horizontale / `velocity` de l'arme.
- `self.schedule(instant, Update::SpawnExplosion(explosion, position, ExplosionOrigin::Mortar(shell, shooter)))`.
- Son de départ du coup au tireur (`shots` du `weapons.ron`), sifflement à l'arrivée (nouveau son).
- Consommation : la bombe chargée est consommée (`Weapon::consume`).

### Interface (`oc_battle_gui`)

- Ordre Engage / Suppress, escouade sélectionnée avec un mortier : LOV depuis le chef d'escouade
  (observateur), plage `[min_range, range]` du mortier ; couleur orange pour opacité < 1.0,
  rouge à partir de 1.0 (au lieu du dégradé vert → rouge).
- HUD escouade : nom du mortier, état « Setting up » / installé, bombes restantes chez l'équipe.
- Sprite d'arme `weapon_mortar.png` (généré par `scripts/generate_weapon_sprites.py`).

### Contenu du mod std1

| Arme | Camp | Portée min / max (jeu) | setup | aim | reload | Poids |
|---|---|---|---|---|---|---|
| 8 cm Granatwerfer 34 | Axe | 60 m / 2 400 m | 12 s | 3 s | 3 s | 62 kg |
| M2 60 mm | US | 45 m / 1 800 m | 8 s | 2.5 s | 2.5 s | 19 kg |
| ML 2-inch | UK | 30 m / 460 m | 4 s | 2 s | 2.5 s | 4.8 kg |

- Obus HE dans `shells.ron` (81 mm plus puissant que 60 mm, 2-inch le plus faible).
- Escouades dans `squads.ron` : « Granatwerfer team », « M2 mortar team », « 2-inch mortar team »
  (tireur + assistant porteur de bombes ; 3 hommes pour le GrW 34).
- Illustrations individus et escouades (`illustrations.png` / `illustrations.ron`).
- Déploiements : Dieppe (2-inch / GrW 34), Mini_D_day et Orchard_battle (M2 / GrW 34).
- Sons libres (départ du coup, sifflement), crédités dans `CREDITS.md`.
- Mod `tests1` : un mortier minimal pour les tests.

### Précisions (relecture)

- **Visibilité d'escouade** : déjà disponible côté serveur (`squad_visible_target`,
  `individual/decide.rs`), réutilisée telle quelle. Cible auto = ennemi visible le plus proche,
  filtré par `can_target` (pas de cible embarquée dans un véhicule : HE inutile contre blindés).
- **Observateur** : le chef d'escouade, comme la LOV affichée au joueur (même s'il est le tireur ;
  le chef mort est déjà remplacé par l'escouade). L'opacité de dispersion est celle de sa ligne de
  vue vers le point visé.
- **Engage** : la cible reste un Individual (`Order::Engage(IndividualIndex)`) ; le point visé est
  sa position, relue avant chaque tir. **Suppress** : point fixe.
- **Reste de l'équipe** : les membres autres que tireur et assistant(s) gardent leur logique
  normale. Le 3e homme du GrW 34 est un second porteur de bombes (assistant de réserve).
- **Ennemi sous la portée minimale** : le tireur reste installé et utilise son arme principale ;
  il reprend le mortier dès qu'une cible repasse à portée.
- **Tirs fratricides** : le tir automatique est refusé si un Individual allié (vivant) se trouve à
  moins de `MORTAR_FRIENDLY_SAFETY` du point visé (rayon de dispersion maximal + `shrapnel_rayon`
  de l'obus) ; le tireur choisit alors la cible suivante ou ne tire pas. Les ordres du joueur
  (Engage / Suppress) ne sont pas soumis à ce garde-fou.
- **Batailles** : on ajoute les équipes uniquement dans les fichiers de déploiement des batailles
  (`*_deploy_a.ron` / `*_deploy_b.ron`), sans toucher OpenCombat_utils.

### Compatibilité

Types archivés modifiés (Individual, Weapon, Intent, Behavior, ExplosionOrigin) : anciens replays
et clients réseau incompatibles.

## Laissé au builder

- Valeurs exactes des constantes (distance assistant, dispersion, plafond d'opacité).
- Placement exact de l'assistant et forme du sprite/illustrations.
- Choix des fichiers sons (licence libre obligatoire).
