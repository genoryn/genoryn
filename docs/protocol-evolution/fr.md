# Évolution du protocole

[English](README.md) · [Deutsch](de.md) · [Español](es.md) · **Français** · [日本語](ja.md) · [한국어](ko.md) · [Português](pt.md) · [Русский](ru.md) · [Türkçe](tr.md) · [简体中文](zh-cn.md)

**Revue interne · 2026-12-17** · [Évolution du protocole](https://genoryn.io/fr/protocol-evolution) · [Rapport technique en anglais](../audit/2026-12-17-protocol-evolution.md)

## Faire évoluer le code sans modifier la chaîne

Une nouvelle implémentation peut-elle vérifier les mêmes paiements que l’ancienne ? Nous avons comparé une version modulaire de Genoryn à la version 1.0.82 pour déterminer les limites de leur compatibilité.

> Ces travaux se poursuivent sur une branche de développement. Les règles du réseau principal et les fichiers proposés au téléchargement restent inchangés. Aucune hauteur de bloc n’a été fixée pour l’activation.

| Blocs du réseau principal rejoués | Résultats identiques sur le Devnet | Paiements de test, un dans chaque sens |
| --- | --- | --- |
| **61 851** | **256 / 256** | **2 / 2** |

## Qu’est-ce qui a changé dans le code ?

La version en développement distingue quatre opérations. Elle prépare les données d’entrée du minage, identifie les blocs, identifie les transactions et prépare les données à signer. Chaque opération conserve ses règles d’origine.

Le code qui chiffre le fichier du portefeuille est désormais distinct de celui qui l’enregistre. Le format du fichier et les contrôles du mot de passe restent inchangés. Ouvrir un portefeuille ne déclenche aucune conversion.

## Deux façons de remplacer un composant

### 01 · Même algorithme, autre implémentation

Nous avons regroupé les données d’entrée de SHA3-256 dans une seule mémoire tampon au lieu de les transmettre par fragments. La version de référence, le nouveau code et cette variante ont donné les mêmes résultats dans les 256 cas, y compris pour les blocs à rejeter.

### 02 · Une règle différente change le résultat

Lors d’une expérience distincte sur le Devnet, nous avons changé la fonction de hachage utilisée pour préparer les données d’entrée du minage. Après 111 résultats identiques, le nœud de test a rejeté, à la hauteur 7, un bloc valide selon les règles de référence. Cela ne s’est produit que sur la chaîne de test.

## Ce que l’audit a vérifié

Nous avons rejoué une copie de la chaîne du réseau principal depuis le bloc de genèse jusqu’au bloc 61 850 inclus. Les 61 851 états enregistrés et les 2 859 transactions concordaient avec la référence. Le rapprochement des montants émis, des frais, des versements, des récompenses restant dues aux mineurs et du solde du fonds de récompenses n’a révélé aucun écart.

Dernier bloc de la copie

`c867eb6c6bf61a53cd714fcff328725f7ef503504c126cbb04cfac311042dcd7`

Cette copie s’arrête à un bloc précis. Les données publiques ne révèlent pas le solde privé de chaque détenteur. Nous avons utilisé des portefeuilles temporaires pour les essais de restauration et de paiement.

Sur le Devnet, le portefeuille Windows fourni avec la version 1.0.82 a envoyé 0,25 GNR de test à la nouvelle compilation et reçu 0,10 GNR en retour. Le moteur fourni indique la version 1.0.71. Chaque nœud a rouvert la base de données de test de l’autre. Les historiques concordaient.

Après une réorganisation de la chaîne, le logiciel de la plateforme d’échange a annulé le crédit d’un dépôt de test. Lorsque le même paiement est réapparu, le logiciel a exigé un examen et empêché un second crédit.

> Cette revue interne a bénéficié de l’aide de l’intelligence artificielle. Elle ne constitue pas une certification indépendante.

## Ce que ces travaux rendent possible

Les équipes de développement peuvent remplacer une implémentation sans hard fork si toutes les entrées valides, tous les résultats et toutes les règles de sélection de la chaîne restent équivalents. Les tests peuvent révéler des différences, mais ils ne peuvent pas démontrer cette équivalence pour chaque bloc à venir.

Un algorithme qui modifie les critères de validité des blocs peut encore nécessiter un hard fork. Un examen cryptographique indépendant, des exercices de restauration et une coordination avec les participants du réseau restent indispensables. Nous visons un siècle de fonctionnement, sans pouvoir le garantir.

## Que devez-vous faire pour votre portefeuille ?

Conservez votre portefeuille actuel et sa sauvegarde chiffrée. Ces travaux ne nécessitent aucun transfert, aucune nouvelle adresse ni aucun téléchargement. Ne saisissez jamais votre phrase de récupération sur un site web.

[Agilité cryptographique dans la version 1.0.82](https://genoryn.io/fr/cryptographic-agility) · [Résultats des tests](../audit/2026-12-17-protocol-evolution.json)
