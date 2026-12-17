# Evolução do protocolo

[English](README.md) · [Deutsch](de.md) · [Español](es.md) · [Français](fr.md) · [日本語](ja.md) · [한국어](ko.md) · **Português** · [Русский](ru.md) · [Türkçe](tr.md) · [简体中文](zh-cn.md)

**Revisão interna · 2026-12-17** · [Evolução do protocolo](https://genoryn.io/pt/protocol-evolution) · [Relatório técnico em inglês](../audit/2026-12-17-protocol-evolution.md)

## Como mudar o código sem alterar a cadeia de blocos

Uma nova implementação consegue verificar os mesmos pagamentos que a anterior? Comparamos uma versão modular do Genoryn com a versão 1.0.82 para identificar os limites da compatibilidade.

> Essas mudanças estão em um ramo de desenvolvimento do código. As regras da rede principal e os arquivos disponíveis para download continuam os mesmos. Ainda não foi definida uma altura de bloco para a ativação.

| Blocos da rede principal reprocessados | Casos com resultados idênticos na Devnet | Pagamentos de teste, um em cada sentido |
| --- | --- | --- |
| **61 851** | **256 / 256** | **2 / 2** |

## O que mudou no código?

A versão em desenvolvimento separa quatro operações. Ela prepara os dados de entrada para a mineração, identifica os blocos, identifica as transações e prepara os dados para assinatura. Cada operação continua seguindo as regras originais.

O código que criptografa o arquivo da carteira agora é separado do código que o salva. O formato do arquivo e a verificação da senha continuam os mesmos. Abrir a carteira não converte o arquivo.

## Duas formas de substituir um componente

### 01 · Mesmo algoritmo, outra implementação

Reunimos os dados de entrada do SHA3-256 em um único buffer em vez de fornecê-los em partes. A versão de referência, o novo código e essa alternativa produziram resultados idênticos nos 256 casos, inclusive na escolha dos blocos a rejeitar.

### 02 · Uma regra diferente muda o resultado

Em um experimento separado na Devnet, mudamos a função de hash usada para preparar os dados de entrada da mineração. Após 111 resultados idênticos, o nó de teste rejeitou, na altura 7, um bloco válido pelas regras de referência. Isso só ocorreu na cadeia de teste.

## O que a auditoria verificou

Reprocessamos uma cópia da cadeia de blocos da rede principal desde o bloco gênese até o bloco 61.850. Os 61.851 estados registrados e as 2.859 transações coincidiram com a referência. A conciliação dos valores emitidos, das taxas, dos pagamentos, das recompensas ainda devidas aos mineradores e do saldo do fundo de recompensas não apontou nenhuma diferença.

Último bloco da cópia

`c867eb6c6bf61a53cd714fcff328725f7ef503504c126cbb04cfac311042dcd7`

A cópia abrange a cadeia até um bloco específico. Os registros públicos não revelam o saldo privado de cada titular. Usamos carteiras temporárias nos testes de recuperação e de pagamento.

Na Devnet, a carteira do Windows incluída no pacote 1.0.82 enviou 0,25 GNR de teste para a nova compilação e recebeu 0,10 GNR de volta. O mecanismo incluído no pacote informa a versão 1.0.71. Cada nó reabriu o banco de dados de teste do outro e os históricos coincidiram.

Após uma reorganização da cadeia, o software da corretora estornou o crédito de um depósito de teste. Quando o mesmo pagamento reapareceu, o sistema exigiu uma análise e impediu um segundo crédito.

> A revisão interna teve o apoio de inteligência artificial. Ela não equivale a uma certificação independente.

## O que essas mudanças permitem

Os desenvolvedores podem substituir uma implementação sem fazer um hard fork se todas as entradas válidas, os resultados e as regras de seleção da cadeia permanecerem equivalentes. Os testes podem revelar diferenças, mas não conseguem comprovar a equivalência para todos os blocos futuros.

Um algoritmo que mude os critérios de validade dos blocos ainda pode exigir um hard fork. Ainda precisamos de uma revisão criptográfica independente, de exercícios de recuperação e de coordenação com os participantes da rede. Nossa meta é manter a rede em funcionamento por um século, mas não podemos garantir esse prazo.

## O que você precisa fazer com sua carteira?

Mantenha sua carteira atual e o backup criptografado. Esta pesquisa não exige que você transfira fundos, gere um novo endereço ou baixe qualquer arquivo. Nunca digite sua frase de recuperação em um site.

[Agilidade criptográfica na versão 1.0.82](https://genoryn.io/pt/cryptographic-agility) · [Resultados dos testes](../audit/2026-12-17-protocol-evolution.json)
