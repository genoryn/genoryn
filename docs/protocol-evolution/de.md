# Weiterentwicklung des Protokolls

[English](README.md) · **Deutsch** · [Español](es.md) · [Français](fr.md) · [日本語](ja.md) · [한국어](ko.md) · [Português](pt.md) · [Русский](ru.md) · [Türkçe](tr.md) · [简体中文](zh-cn.md)

**Interne Prüfung · 2026-12-17** · [Weiterentwicklung des Protokolls](https://genoryn.io/de/protocol-evolution) · [Technischer Bericht auf Englisch](../audit/2026-12-17-protocol-evolution.md)

## Neuer Code, unveränderte Blockchain

Kann eine neue Implementierung dieselben Zahlungen prüfen wie die bisherige? Wir haben eine modular aufgebaute Version von Genoryn mit Version 1.0.82 verglichen und untersucht, wo die Grenzen der Kompatibilität liegen.

> Die Änderungen liegen in einem Entwicklungszweig. Die Regeln des Mainnets und die zum Download angebotenen Versionen sind unverändert. Für die Aktivierung wurde keine Blockhöhe festgelegt.

| Erneut verarbeitete Mainnet-Blöcke | Übereinstimmende Testfälle im Devnet | Testzahlungen, eine je Richtung |
| --- | --- | --- |
| **61 851** | **256 / 256** | **2 / 2** |

## Was hat sich am Code geändert?

In der Entwicklungsversion sind vier Aufgaben getrennt. Der Code bereitet die Eingabedaten für das Mining vor, ermittelt die Kennungen von Blöcken und Transaktionen jeweils separat und stellt die zu signierenden Daten zusammen. Für jede Aufgabe gelten weiterhin die bisherigen Regeln.

Der Code zum Verschlüsseln einer Wallet-Datei ist jetzt vom Code zum Speichern getrennt. Das Dateiformat und die Passwortprüfung bleiben unverändert. Beim Öffnen wird die Wallet nicht konvertiert.

## Zwei Wege, eine Komponente auszutauschen

### 01 · Gleicher Algorithmus, andere Implementierung

Wir haben die Eingabedaten für SHA3-256 in einem einzigen Puffer zusammengeführt, statt sie stückweise zu übergeben. Die Referenzversion, der neue Code und diese Variante lieferten in allen 256 Testfällen dieselben Ergebnisse. Auch bei der Ablehnung von Blöcken stimmten sie überein.

### 02 · Andere Regel, anderes Ergebnis

In einem separaten Versuch im Devnet haben wir die Hashfunktion geändert, mit der die Eingabedaten für das Mining vorbereitet werden. Nach 111 übereinstimmenden Testfällen lehnte der Testknoten auf Höhe 7 einen nach den Referenzregeln gültigen Block ab. Das geschah ausschließlich auf der Test-Blockchain.

## Was die Prüfung bestätigt hat

Wir haben eine gespeicherte Kopie des Mainnets vom Genesisblock bis einschließlich Block 61.850 erneut verarbeitet. Alle 61.851 erfassten Zustände stimmten mit der Referenz überein. Der Vergleich umfasste 2.859 Transaktionen. Die Beträge für neu ausgegebene GNR, Gebühren, Auszahlungen, noch ausstehende Mining-Vergütungen und den Belohnungspool gingen exakt auf.

Letzter Block der gespeicherten Kopie

`c867eb6c6bf61a53cd714fcff328725f7ef503504c126cbb04cfac311042dcd7`

Die gespeicherte Kopie endet bei einem festgelegten Block. Aus den öffentlichen Daten lässt sich das private Guthaben einzelner Personen nicht ablesen. Für die Wiederherstellungs- und Zahlungstests haben wir temporäre Wallets verwendet.

Im Devnet sendete die Windows-Wallet aus dem Paket 1.0.82 zunächst 0,25 Test-GNR an die Wallet der neuen Version und erhielt 0,10 Test-GNR zurück. Die mitgelieferte Engine meldet Version 1.0.71. Beide Knoten konnten die Testdatenbank des jeweils anderen erneut öffnen. Die Historien stimmten überein.

Nach einer Reorganisation der Blockchain machte die Börsensoftware die Gutschrift einer Testeinzahlung rückgängig. Als dieselbe Zahlung erneut auftauchte, verlangte die Software eine Prüfung und verhinderte eine doppelte Gutschrift.

> Bei dieser internen Prüfung kam KI unterstützend zum Einsatz. Eine unabhängige Zertifizierung liegt damit nicht vor.

## Was dadurch möglich wird

Entwickler können eine Implementierung ohne Hard Fork austauschen, wenn alle gültigen Eingaben, die Ergebnisse und die Regeln für die Auswahl der Blockchain gleichwertig bleiben. Tests können Abweichungen aufdecken. Sie können die Gleichwertigkeit für jeden künftigen Block jedoch nicht beweisen.

Ändert ein Algorithmus, welche Blöcke gültig sind, kann weiterhin ein Hard Fork erforderlich sein. Eine unabhängige kryptografische Prüfung, Wiederherstellungsübungen und die Abstimmung mit den Netzwerkteilnehmern bleiben notwendig. Wir streben eine Betriebsdauer von hundert Jahren an. Garantieren können wir sie nicht.

## Was solltest du mit deiner Wallet tun?

Behalte deine aktuelle Wallet und deine verschlüsselte Sicherungskopie. Für diese Untersuchung musst du weder Geld überweisen noch eine neue Adresse anlegen oder etwas herunterladen. Gib deine Wiederherstellungsphrase niemals auf einer Website ein.

[Kryptografische Agilität in Version 1.0.82](https://genoryn.io/de/cryptographic-agility) · [Testergebnisse](../audit/2026-12-17-protocol-evolution.json)
