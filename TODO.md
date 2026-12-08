- Faire une passe global de refacto sur tout les Vec3 pour en faire des WorldVec3 et ScreenVec3, et surtyper les f32, etc
- Suppress do not apply on tank crew; shell_inaccuracy (embarked.rs) must ignore it
- use fastrand in random.rs

- Des fois des squads restent selectionnées quand on fait ses déplacements (deploiement)
- Manque bruit de tir du char
- Implémenter la visibilité résiduelle
- Battle end : la map n'était pas à jour (click View map)
- Ajouter des bruits de soldats pour l'ambiance (paroles)
- Ajouter bruit char qui roule / maneauvre

- shell explosion font trop de mort - réduire probabilité death zone ? stopper shrappnel au premier corps
- armes riffle/machine gun toujours trop précises
- tank pas assez pécis parfois; il y a un problème de score opacité ? si opacité sur la fin, juste choisir un point "end" un peu aléatoire mais moin inaccurate

- drag and drop order should not deselect currently selected squads
- drag and drop unit on minimap move it
- quand redonne ordre defend/hide (drag n drop too) : replace soldiers
- les spawn zones partagés : je pouvais deplacer dessus, il ne faut pas
- retirer les maker individual et chemins a suivre (hors debug)
- quand tir en rafale, le nb de bullet ne descend que d'un
----
dieppe : 
 - underbrush trop opacité ? fôret
 - trunk pas aux bon endroits
 - trunk ne doit pas intercepter shells
 - j'ai vu des axis tirer à travers les maison sur des centaines de metres (les murs devraient collision ?!) IA ?
 - ia : les soldats devraient rester dans les tranchés, là ils en sortent

 - `just build-for-basecamp-dev && cargo run --bin oc_basecamp` ne semble pas avoir la dernière version de oc_battle_gui
 - marker engage doit suivre individual (que quand il est visible)
 - ca touche (tirs) encore trop bien
 - le muret ne protégeait pas assez on dirait voir pas du tout ?!
 - BUG ?! soldat juste devant un mour: vu bloqué (lov) j'ai fait la modif pourtant
