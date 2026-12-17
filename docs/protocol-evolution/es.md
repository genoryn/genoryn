# Evolución del protocolo

[English](README.md) · [Deutsch](de.md) · **Español** · [Français](fr.md) · [日本語](ja.md) · [한국어](ko.md) · [Português](pt.md) · [Русский](ru.md) · [Türkçe](tr.md) · [简体中文](zh-cn.md)

**Revisión interna · 2026-12-17** · [Evolución del protocolo](https://genoryn.io/es/protocol-evolution) · [Informe técnico en inglés](../audit/2026-12-17-protocol-evolution.md)

## Cómo cambiar el código sin alterar la cadena

¿Puede una implementación nueva verificar los mismos pagos que una anterior? Comparamos una versión modular de Genoryn con la 1.0.82 para determinar hasta dónde llega la compatibilidad.

> Estos cambios están en una rama de desarrollo. Las reglas de la red principal y los archivos disponibles para descargar siguen intactos. No se ha fijado una altura de bloque para la activación.

| Bloques de la red principal procesados de nuevo | Casos con resultados idénticos en Devnet | Pagos de prueba, uno en cada sentido |
| --- | --- | --- |
| **61 851** | **256 / 256** | **2 / 2** |

## ¿Qué cambió en el código?

La versión en desarrollo separa cuatro operaciones. Prepara los datos de entrada para la minería, identifica los bloques, identifica las transacciones y prepara los datos que se van a firmar. Cada operación conserva sus reglas originales.

El código que cifra el archivo de la billetera ahora es independiente del que lo guarda. El formato del archivo y la verificación de la contraseña siguen igual. Abrir una billetera no convierte el archivo a otro formato.

## Dos formas de sustituir un componente

### 01 · Mismo algoritmo, distinta implementación

Reunimos los datos de entrada de SHA3-256 en un único búfer en lugar de pasarlos por partes. La versión de referencia, el código nuevo y esta alternativa coincidieron en los 256 casos, incluso al decidir qué bloques rechazar.

### 02 · Al cambiar la regla, cambia el resultado

En un experimento aparte en Devnet, cambiamos la función hash que prepara los datos de entrada para la minería. Tras coincidir en 111 casos, el nodo de prueba rechazó a la altura 7 un bloque válido según las reglas de referencia. Esto solo ocurrió en la cadena de prueba.

## Qué verificó la auditoría

Volvimos a procesar una copia de la cadena de la red principal desde el bloque génesis hasta el bloque 61 850. Los 61 851 estados registrados coincidieron con la referencia, incluidas 2 859 transacciones. Las cifras de emisión, comisiones, pagos, recompensas pendientes de los mineros y saldo del fondo de recompensas cuadraron exactamente.

Último bloque de la copia

`c867eb6c6bf61a53cd714fcff328725f7ef503504c126cbb04cfac311042dcd7`

La copia abarca la cadena hasta un bloque concreto. Los registros públicos no revelan el saldo privado de cada titular. Usamos billeteras temporales para las pruebas de recuperación y de pagos.

En Devnet, la billetera de Windows incluida en el paquete 1.0.82 envió 0,25 GNR de prueba a la nueva compilación y recibió 0,10 GNR de vuelta. El motor incluido indica que su versión es la 1.0.71. Cada nodo volvió a abrir la base de datos de prueba del otro y los historiales coincidieron.

Tras una reorganización de la cadena, el software del exchange revirtió el abono de un depósito de prueba. Cuando el mismo pago reapareció, exigió una revisión e impidió que se abonara dos veces.

> La revisión interna contó con la ayuda de inteligencia artificial. No constituye una certificación independiente.

## Qué permite este cambio

Los desarrolladores pueden sustituir una implementación sin recurrir a un hard fork si se mantiene la equivalencia de todas las entradas válidas, los resultados y las reglas de selección de la cadena. Las pruebas pueden detectar diferencias, pero no demostrar la equivalencia para todos los bloques futuros.

Un algoritmo que cambie los criterios de validez de los bloques podría requerir un hard fork. Aún hacen falta una revisión criptográfica independiente, simulacros de recuperación y coordinación con los participantes de la red. Aspiramos a que la red funcione durante un siglo, aunque no podemos garantizarlo.

## ¿Qué debes hacer con tu billetera?

Conserva tu billetera actual y tu copia de seguridad cifrada. Esta investigación no requiere que transfieras fondos, generes una nueva dirección ni descargues nada. Nunca introduzcas tu frase de recuperación en un sitio web.

[Agilidad criptográfica en la versión 1.0.82](https://genoryn.io/es/cryptographic-agility) · [Resultados de las pruebas](../audit/2026-12-17-protocol-evolution.json)
