<?xml version="1.0" encoding="utf-8"?>
<!-- genoryn.io/updates.xml as a page, for browsers that still apply XSLT. Browsers without
     XSLT (Chrome and Edge from 158) use updates.css instead; feed readers use neither. -->
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:a="http://www.w3.org/2005/Atom" xmlns:xh="http://www.w3.org/1999/xhtml" exclude-result-prefixes="a xh">
  <xsl:output method="html" encoding="utf-8" doctype-system="about:legacy-compat"/>

  <xsl:template name="day">
    <xsl:param name="d"/>
    <xsl:variable name="m" select="number(substring($d, 6, 2))"/>
    <xsl:value-of select="number(substring($d, 9, 2))"/>
    <xsl:text> </xsl:text>
    <xsl:choose>
      <xsl:when test="$m = 1">January</xsl:when><xsl:when test="$m = 2">February</xsl:when>
      <xsl:when test="$m = 3">March</xsl:when><xsl:when test="$m = 4">April</xsl:when>
      <xsl:when test="$m = 5">May</xsl:when><xsl:when test="$m = 6">June</xsl:when>
      <xsl:when test="$m = 7">July</xsl:when><xsl:when test="$m = 8">August</xsl:when>
      <xsl:when test="$m = 9">September</xsl:when><xsl:when test="$m = 10">October</xsl:when>
      <xsl:when test="$m = 11">November</xsl:when><xsl:otherwise>December</xsl:otherwise>
    </xsl:choose>
    <xsl:text> </xsl:text>
    <xsl:value-of select="substring($d, 1, 4)"/>
  </xsl:template>

  <xsl:template match="/a:feed">
    <html lang="en">
      <head>
        <meta charset="utf-8"/>
        <meta name="viewport" content="width=device-width, initial-scale=1"/>
        <meta name="robots" content="noindex, follow"/>
        <title><xsl:value-of select="a:title"/> · feed</title>
        <link rel="icon" href="/assets/genoryn-mark-dark.svg" type="image/svg+xml"/>
        <link rel="stylesheet" href="/updates.css"/>
      </head>
      <body class="xsl">
        <main>
          <header class="top">
            <a class="logo" href="/"><img src="/assets/genoryn-mark-dark.svg" width="28" height="28" alt=""/>Genoryn Krypton</a>
            <span class="pill">Atom feed</span>
          </header>
          <h1><xsl:value-of select="a:title"/></h1>
          <p class="lead"><xsl:copy-of select="a:subtitle/xh:div/node()"/></p>
          <p class="addr"><span>Feed address</span><code><xsl:value-of select="a:link[@rel='self']/@href"/></code></p>
          <xsl:for-each select="a:entry">
            <article class="entry">
              <time datetime="{substring(a:updated, 1, 10)}">
                <xsl:call-template name="day"><xsl:with-param name="d" select="a:updated"/></xsl:call-template>
              </time>
              <h2><a href="{a:link/@href}"><xsl:value-of select="a:title"/></a></h2>
              <div class="body"><xsl:copy-of select="a:content/xh:div/node()"/></div>
            </article>
          </xsl:for-each>
        </main>
      </body>
    </html>
  </xsl:template>
</xsl:stylesheet>
