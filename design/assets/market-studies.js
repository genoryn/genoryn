/* GNR market charts. Only the public OHLCV series enters this module.
   Time is Unix seconds. Price and volume are already in display units. */
(function (root, create) {
  "use strict";
  const api = Object.freeze(create());
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.GKStudies = api;
})(globalThis, function () {
  "use strict";

  const DAY = 86400;
  const columns = ["time", "open", "high", "low", "close", "volume", "sma20", "ema12", "ema26",
    "bbUpper", "bbLower", "vwap", "rsi14", "macd", "signal", "histogram", "atr14"];
  const finite = n => Number.isFinite(n) && n >= 0 && n <= 1e24;
  const clamp = (x, lo, hi) => Math.max(lo, Math.min(hi, x));

  // Seed with a simple mean. Wilder's smoothing (RSI and ATR) uses 1 / N.
  function average(n, alpha = 2 / (n + 1)) {
    let count = 0, total = 0, value = null;
    return x => {
      if (count < n) {
        total += x;
        if (++count === n) value = total / n;
      } else value += alpha * (x - value);
      return value;
    };
  }

  function build(rows, interval) {
    if (!Array.isArray(rows) || rows.length > 20000 || !Number.isSafeInteger(interval) ||
        interval < 1 || interval > 31 * DAY) throw new RangeError("Invalid candle series or interval");
    const buckets = new Map();
    for (const item of rows) {
      if (!item || typeof item !== "object") continue;
      const { time, open, high, low, close, volume } = item;
      if (!Number.isSafeInteger(time) || time < 0 || time > 253402300799 ||
          ![open, high, low, close, volume].every(finite) || low <= 0 ||
          high < Math.max(open, close) || low > Math.min(open, close)) continue;
      // A duplicate timestamp is ambiguous. Do not double-count its volume.
      buckets.set(time, buckets.has(time) ? null : { time, open, high, low, close, volume });
    }
    const bars = [...buckets.values()].filter(Boolean).sort((a, b) => a.time - b.time);
    const fast = average(12), slow = average(26), trigger = average(9);
    const atr = average(14, 1 / 14), up = average(14, 1 / 14), down = average(14, 1 / 14);
    let date, weighted = 0, volume = 0;
    const window = [];
    // Sparse markets: count only observed bars. Never insert trades or hold
    // forward a stale close. The renderer breaks all lines at missing times.
    for (let i = 0; i < bars.length; i++) {
      const bar = bars[i], prev = bars[i - 1];
      const { close, high, low, time } = bar;
      bar.gap = !!prev && time - prev.time !== interval;
      window.push(close);
      if (window.length > 20) window.shift();
      bar.sma20 = bar.bbUpper = bar.bbLower = null;
      if (window.length === 20) {
        const mean = window.reduce((s, n) => s + n, 0) / 20;
        const sigma = Math.sqrt(window.reduce((s, n) => s + (n - mean) ** 2, 0) / 20);
        bar.sma20 = mean;
        bar.bbUpper = mean + 2 * sigma;
        bar.bbLower = mean - 2 * sigma;
      }
      bar.ema12 = fast(close);
      bar.ema26 = slow(close);
      bar.macd = bar.ema26 === null ? null : bar.ema12 - bar.ema26;
      bar.signal = bar.macd === null ? null : trigger(bar.macd);
      bar.histogram = bar.signal === null ? null : bar.macd - bar.signal;
      bar.atr14 = atr(prev ? Math.max(high - low, Math.abs(high - prev.close),
        Math.abs(low - prev.close)) : high - low);
      bar.rsi14 = null;
      if (prev) {
        const gain = up(Math.max(0, close - prev.close));
        const loss = down(Math.max(0, prev.close - close));
        if (gain !== null) bar.rsi14 = gain + loss === 0 ? 50 : 100 * gain / (gain + loss);
      }
      const day = Math.floor(time / DAY);
      if (day !== date) { date = day; weighted = volume = 0; }
      weighted += (high + low + close) / 3 * bar.volume;
      volume += bar.volume;
      bar.vwap = volume ? weighted / volume : null;
    }
    return bars;
  }

  function csv(bars) {
    // No free-form headings, localized numbers, user labels or text values.
    const lines = bars.map(b => columns.map(k => Number.isFinite(b[k]) ? String(b[k]) : "").join(","));
    return [columns.join(","), ...lines, ""].join("\r\n");
  }

  const locales = {
    en: [
      "Chart", "Volume", "Indicators", "Compare", "Price level", "Trend line", "Clear drawings", "Reset view",
      "Zoom in", "Zoom out", "Expand", "Close", "No data", "Drag to pan. Scroll to zoom.",
      "Choose a candle to compare closes.", "Select a price.", "Select two points.", "Select the endpoint.",
      "Only observed candles count. Gaps have no data.", "Export all candles", "Restore", "Candles", "Line"
    ],
    de: [
      "Diagramm", "Volumen", "Indikatoren", "Vergleichen", "Preisniveau", "Trendlinie", "Zeichnungen löschen", "Ansicht zurücksetzen",
      "Vergrößern", "Verkleinern", "Vergrößerte Ansicht", "Schließen", "Keine Daten", "Ziehen zum Verschieben. Scrollen zum Zoomen.",
      "Eine Kerze zum Vergleich der Schlusskurse wählen.", "Einen Preis auswählen.", "Zwei Punkte wählen.", "Endpunkt wählen.",
      "Nur erfasste Kerzen zählen. Lücken enthalten keine Daten.", "Alle Kerzen exportieren", "Wiederherstellen", "Kerzen", "Linie"
    ],
    es: [
      "Gráfico", "Volumen", "Indicadores", "Comparar", "Nivel de precio", "Línea de tendencia", "Borrar dibujos", "Restablecer vista",
      "Acercar", "Alejar", "Ampliar", "Cerrar", "Sin datos", "Arrastra para desplazar. Usa la rueda para ampliar.",
      "Elige una vela para comparar cierres.", "Elige un precio.", "Elige dos puntos.", "Elige el punto final.",
      "Solo se cuentan velas observadas. Los huecos indican falta de datos.", "Exportar todas las velas", "Restaurar", "Velas", "Línea"
    ],
    fr: [
      "Graphique", "Volume", "Indicateurs", "Comparer", "Niveau de prix", "Ligne de tendance", "Effacer les tracés", "Réinitialiser la vue",
      "Zoom avant", "Zoom arrière", "Agrandir", "Fermer", "Aucune donnée", "Glisser pour déplacer. Utiliser la molette pour zoomer.",
      "Choisissez une bougie pour comparer les clôtures.", "Choisissez un prix.", "Sélectionnez deux points.", "Choisissez le point final.",
      "Seules les bougies observées comptent. Les espaces indiquent les données absentes.", "Exporter toutes les bougies", "Restaurer", "Bougies", "Ligne"
    ],
    pt: [
      "Gráfico", "Volume", "Indicadores", "Comparar", "Nível de preço", "Linha de tendência", "Limpar desenhos", "Redefinir vista",
      "Aproximar", "Afastar", "Ampliar", "Fechar", "Sem dados", "Arraste para mover. Use a roda para ampliar.",
      "Escolha uma vela para comparar fechamentos.", "Selecione um preço.", "Escolha dois pontos.", "Escolha o ponto final.",
      "Só contam as velas observadas. Os intervalos vazios indicam falta de dados.", "Exportar todas as velas", "Restaurar", "Velas", "Linha"
    ],
    ru: [
      "График", "Объём", "Индикаторы", "Сравнить", "Уровень цены", "Линия тренда", "Удалить линии", "Сбросить вид",
      "Приблизить", "Отдалить", "Развернуть", "Закрыть", "Нет данных", "Перетаскивайте для прокрутки. Колесо меняет масштаб.",
      "Выберите свечу для сравнения цен закрытия.", "Выберите цену.", "Выберите две точки.", "Выберите конечную точку.",
      "Учитываются только наблюдаемые свечи. В пропусках нет данных.", "Экспорт всех свечей", "Свернуть", "Свечи", "Линия"
    ],
    tr: [
      "Grafik", "Hacim", "Göstergeler", "Karşılaştır", "Fiyat seviyesi", "Trend çizgisi", "Çizimleri sil", "Görünümü sıfırla",
      "Yakınlaştır", "Uzaklaştır", "Büyüt", "Kapat", "Veri yok", "Kaydırmak için sürükleyin. Yakınlaştırmak için tekerleği kullanın.",
      "Kapanışları karşılaştırmak için bir mum seçin.", "Bir fiyat seçin.", "İki nokta seçin.", "Bitiş noktasını seçin.",
      "Yalnızca gözlemlenen mumlar sayılır. Boşluklarda veri yoktur.", "Tüm mumları dışa aktar", "Geri yükle", "Mumlar", "Çizgi"
    ],
    ja: [
      "チャート", "出来高", "指標", "比較", "価格水準", "トレンドライン", "描画を消去", "表示をリセット",
      "拡大", "縮小", "画面を広げる", "閉じる", "データなし", "ドラッグで移動、スクロールで拡大・縮小。",
      "終値を比較する足を選択してください。", "価格を選択してください。", "2点を選択してください。", "終点を選択してください。",
      "観測された足だけを使用します。空白期間にはデータがありません。", "全ローソク足をエクスポート", "元に戻す", "ローソク足", "折れ線"
    ],
    ko: [
      "차트", "거래량", "지표", "비교", "가격선", "추세선", "그리기 지우기", "보기 초기화",
      "확대", "축소", "화면 확장", "닫기", "데이터 없음", "드래그하여 이동하고 스크롤하여 확대하세요.",
      "종가를 비교할 캔들을 선택하세요.", "가격을 선택하세요.", "두 지점을 선택하세요.", "끝점을 선택하세요.",
      "관측된 캔들만 집계합니다. 빈 구간에는 데이터가 없습니다.", "모든 캔들 내보내기", "복원", "캔들", "선"
    ],
    zh: [
      "图表", "成交量", "指标", "比较", "价格水平线", "趋势线", "清除绘图", "重置视图",
      "放大", "缩小", "全屏显示", "关闭", "暂无数据", "拖动平移，滚动缩放。",
      "选择一根蜡烛来比较收盘价。", "选择价格。", "选择两个点。", "选择终点。",
      "只统计已观察到的蜡烛。空白时段没有数据。", "导出全部蜡烛", "还原", "蜡烛图", "折线图"
    ]
  };
  const styles = `
    :host{display:block;color:var(--text-primary,#fff);font:500 13px/1.4 var(--font-sans,system-ui)}
    *{box-sizing:border-box}
    .sheet{background:var(--bg-card,#101010);height:100%;display:flex;flex-direction:column;overflow:auto}
    .row,.tools,.group,.read,.foot{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
    .row,.tools,.read,.foot{padding:10px 16px;border-bottom:1px solid var(--line,#333)}
    .row{gap:8px}.top{margin-right:auto;display:grid;gap:2px}.top b{font:700 19px var(--font-display,system-ui);letter-spacing:-.5px}
    small,.foot{font-size:12px;color:var(--text-secondary,#aaa)}
    button,select{border:1px solid var(--line-strong,#444);border-radius:8px;padding:6px 10px;background:var(--bg-app,#090909);font:inherit;color:inherit;min-height:33px;cursor:pointer}
    button:hover,select:hover{border-color:currentColor}button:focus-visible,select:focus-visible,canvas:focus-visible{outline:2px solid currentColor;outline-offset:-2px}
    button[aria-pressed=true]{background:var(--text-primary,#fff);color:var(--bg-app,#090909);border-color:transparent}
    button:disabled{cursor:default;opacity:.35}.icon{min-width:34px;padding:3px 6px;font-size:17px}
    .tools{gap:8px 14px}.tools .group:last-child{margin-left:auto}.group{gap:4px}
    .pill{display:inline-flex;gap:6px;align-items:center}.pill i{width:16px;height:0;border-bottom:2px solid}
    .read{font:12px/1.45 var(--font-mono,monospace);font-variant-numeric:tabular-nums;gap:4px 16px}
    .read span{max-width:100%;overflow-wrap:anywhere}.read b{white-space:normal} .read b{font-weight:600;color:var(--text-primary,#fff)}
    .read,.axis{color:var(--text-secondary,#aaa)}
    .plot{position:relative;flex:1 0 275px;min-width:0;background:var(--bg-app,#090909)}
    canvas{position:absolute;inset:0;width:100%;height:100%;touch-action:none;cursor:crosshair}
    .foot{justify-content:space-between;gap:4px 16px;border-top:1px solid var(--line,#333);border-bottom:none}
    @media(max-width:720px){.row,.tools,.read,.foot{padding:8px}.top b{font-size:16px}button,select{font-size:12px;padding:5px 7px}
      .tools{gap:6px}.tools .group:first-child,.tools .group:nth-child(2){display:contents}.tools .group:last-child{margin-left:0}.read{font-size:11px;gap:2px 10px} .plot{flex-basis:236px}.foot,small{font-size:11px}.icon{min-width:31px}}
  `;
  let active;
  function open({ rows, interval, unit = "sat", volumeUnit = "GNR", lang = "en" }) {
    let bars = build(rows, interval);
    active?.close();
    const code = String(lang).toLowerCase().split(/[-_]/)[0];
    const t = Object.hasOwn(locales, code) ? locales[code] : locales.en;
    unit = String(unit).slice(0, 18);
    volumeUnit = String(volumeUnit).slice(0, 12);
    const span = interval % DAY === 0 ? interval / DAY + "D" : interval % 3600 === 0 ?
      interval / 3600 + "h" : interval % 60 === 0 ? interval / 60 + "m" : interval + "s";
    const dialog = document.createElement("dialog");
    dialog.setAttribute("aria-label", "GNR / BTC · " + t[0]);
    dialog.id = "gk-studies";
    const holder = document.createElement("div");
    holder.style.height = "100%";
    dialog.append(holder);
    const shadow = holder.attachShadow({ mode: "open" });
    function element(parent, tag, cls, label) {
      const el = document.createElement(tag);
      if (cls) el.className = cls;
      if (label !== undefined) el.textContent = label;
      parent.append(el);
      return el;
    }
    element(shadow, "style", "", styles);
    const sheet = element(shadow, "div", "sheet");
    function button(parent, label, action, icon) {
      const el = element(parent, "button", icon ? "icon" : "", icon || label);
      el.type = "button";
      el.title = label;
      el.setAttribute("aria-label", label);
      el.addEventListener("click", action);
      return el;
    }
    const toggled = (btn, on) => btn.setAttribute("aria-pressed", String(on));
    const top = element(sheet, "div", "row"), title = element(top, "div", "top");
    element(title, "b", "", "GNR / BTC · " + t[0]);
    element(title, "small", "", span + " · " + unit + " · UTC");
    const exportButton = button(top, t[19], () => {
      const url = URL.createObjectURL(new Blob([csv(bars)], { type: "text/csv;charset=utf-8" }));
      const a = element(sheet, "a");
      a.href = url;
      a.download = "gnr-ohlcv-" + interval + "s.csv";
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 30000);
    }, "CSV");
    exportButton.className = "";
    let expanded = false;
    function size() {
      Object.assign(dialog.style, {
        padding: "0", margin: "auto", background: "var(--bg-card,#111)", color: "var(--text-primary,#fff)",
        border: "1px solid var(--line-strong,#444)", borderRadius: expanded ? "0" : "16px",
        height: expanded ? "100dvh" : "min(92dvh, 920px)", width: expanded ? "100vw" : "min(97vw, 1430px)",
        maxHeight: "100dvh", maxWidth: "100vw", overflow: "hidden", boxShadow: "0 0 0 100vmax #0009"
      });
    }
    const expand = button(top, t[10], () => {
      expanded = !expanded; size();
      expand.title = expanded ? t[20] : t[10];
      expand.setAttribute("aria-label", expand.title);
      expand.textContent = expanded ? "↙" : "⛶";
    }, "⛶");
    button(top, t[11], close, "×");
    const tools = element(sheet, "div", "tools");
    const overlay = element(tools, "div", "group");
    overlay.setAttribute("role", "group");
    overlay.setAttribute("aria-label", t[2]);
    const plotTypes = element(tools, "div", "group");
    const drawings = element(tools, "div", "group");
    const zoomTools = element(tools, "div", "group");
    const readout = element(sheet, "div", "read");
    const plot = element(sheet, "div", "plot"), canvas = element(plot, "canvas");
    canvas.tabIndex = 0;
    canvas.setAttribute("aria-label", t[0] + " · " + t[13]);
    const ctx = canvas.getContext("2d");
    const details = element(sheet, "div", "read");
    const foot = element(sheet, "div", "foot"), hint = element(foot, "span");
    element(foot, "span", "", t[18]);
    const series = [
      ["SMA 20", ["sma20"], []], ["EMA 12/26", ["ema12", "ema26"], [7, 3]],
      ["BB 20 · 2σ", ["bbLower", "bbUpper"], [2, 3]], ["VWAP", ["vwap"], [10, 3, 2, 3]]
    ];
    const lower = { volume: t[1], rsi14: "RSI 14", macd: "MACD 12/26/9", atr14: "ATR 14" };
    const enabled = new Set([0]);
    const overlays = series.map(([label, , dash], i) => {
      const b = button(overlay, label, () => {
        if (enabled.has(i)) enabled.delete(i); else enabled.add(i);
        toggled(b, enabled.has(i)); schedule();
      });
      b.className = "pill";
      const mark = element(b, "i");
      mark.style.borderBottomStyle = ["solid", "dashed", "dotted", "double"][i];
      if (i === 3) mark.style.borderWidth = "3px";
      b.prepend(mark);
      toggled(b, enabled.has(i)); return b;
    });
    const picker = element(plotTypes, "select");
    picker.setAttribute("aria-label", t[2]);
    for (const [key, label] of Object.entries(lower)) element(picker, "option", "", label).value = key;
    picker.onchange = schedule;
    let lineOnly = false, tool = 0, first = null, basis = null;
    const marks = [], toolButtons = [];
    const chartType = button(plotTypes, t[22], () => {
      lineOnly = !lineOnly;
      chartType.title = lineOnly ? t[21] : t[22];
      chartType.setAttribute("aria-label", chartType.title);
      chartType.textContent = lineOnly ? "Ⅲ" : "⌁"; schedule();
    }, "⌁");
    function choose(id) {
      first = null;
      tool = id;
      toolButtons.forEach((b, i) => toggled(b, id === i + 1));
      schedule();
    }
    [t[3], t[4], t[5]].forEach((label, i) => {
      const b = button(drawings, label, () => choose(tool === i + 1 ? 0 : i + 1), ["Δ%", "━", "╱"][i]);
      toggled(b, false); toolButtons.push(b);
    });
    const erase = button(drawings, t[6], () => { marks.length = 0; basis = null; choose(0); }, "⌫");
    let hover = null, drag = null, visible, end, layout, pending = 0, disposed = false;
    const latest = () => bars.at(-1)?.time ?? 0;
    const earliest = () => bars[0]?.time ?? 0;
    function constrain() {
      visible = clamp(Math.round(visible), 6, Math.max(12, 1 + Math.ceil((latest() - earliest()) / interval)));
      end = clamp(end, Math.min(latest(), earliest() + (visible - 1) * interval), latest());
    }
    function reset() {
      hover = null;
      visible = Math.max(15, Math.floor(plot.clientWidth / 11));
      end = latest(); constrain(); choose(0);
    }
    function zoom(factor, focus = 1) {
      const old = visible;
      visible *= factor;
      constrain();
      end += Math.round((visible - old) * (1 - focus)) * interval;
      constrain(); schedule();
    }
    button(zoomTools, t[9], () => zoom(1.4), "−");
    button(zoomTools, t[8], () => zoom(0.7), "+");
    button(zoomTools, t[7], reset, "↺");
    const precision = new Intl.NumberFormat(t === locales.en ? "en" : code, { maximumSignificantDigits: 11 });
    const fmt = n => Number.isFinite(n) ? precision.format(n) : "—";
    const stamp = at => new Date(at * 1000).toISOString().slice(0, interval < 60 ? 19 : 16).replace("T", " ");
    const short = n => Number(n.toPrecision(6)).toString();
    function read(box, values) {
      const content = values.map(([name, value]) => {
        const span = document.createElement("span");
        span.textContent = name + " ";
        element(span, "b", "", value);
        return span;
      });
      box.replaceChildren(...content);
    }
    function schedule() {
      if (!disposed && !pending) pending = requestAnimationFrame(draw);
    }
    function draw() {
      pending = 0;
      const w = plot.clientWidth, h = plot.clientHeight;
      if (!w || !h) return;
      const dpr = Math.min(2, window.devicePixelRatio || 1);
      if (canvas.width !== Math.floor(w * dpr) || canvas.height !== Math.floor(h * dpr)) {
        canvas.width = Math.floor(w * dpr); canvas.height = Math.floor(h * dpr);
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);
      const colors = getComputedStyle(sheet);
      const ink = colors.color, muted = colors.getPropertyValue("--text-secondary").trim() || "#aaa";
      const grid = colors.getPropertyValue("--line-strong").trim() || "#444";
      ctx.font = "11px ui-monospace,Consolas,monospace";
      ctx.textBaseline = "middle";
      function line(x1, y1, x2, y2, color, dash = []) {
        ctx.beginPath(); ctx.setLineDash(dash); ctx.strokeStyle = color;
        ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke();
      }
      function label(text, x, y, color = muted, align = "left") {
        ctx.fillStyle = color; ctx.textAlign = align; ctx.fillText(text, x, y);
      }
      erase.disabled = !(marks.length || first || basis);
      exportButton.disabled = !bars.length;
      hint.textContent = first ? t[17] : t[13 + tool];
      const start = end - (visible - 1) * interval;
      const view = bars.filter(b => b.time >= start && b.time <= end);
      const left = 11, right = w - 87, top = 15, bottom = Math.floor(h * 0.69);
      const sub = bottom + 24, base = h - 26, step = (right - left) / visible;
      const xx = at => left + (0.5 + (at - start) / interval) * step;
      const values = view.flatMap(b => [b.low, b.high]);
      for (const i of enabled) for (const k of series[i][1])
        for (const b of view) if (b[k] !== null) values.push(b[k]);
      const lo = values.reduce((a, b) => Math.min(a, b), Infinity);
      const hi = values.reduce((a, b) => Math.max(a, b), -Infinity);
      const pad = (hi - lo || Math.abs(lo)) * .07;
      const yy = p => top + (hi + pad - p) / (hi - lo + 2 * pad) * (bottom - top);
      const price = y => hi + pad - (y - top) / (bottom - top) * (hi - lo + 2 * pad);
      const time = x => start + clamp(Math.floor((x - left) / step), 0, visible - 1) * interval;
      layout = { left, right, top, bottom, price, time, step, hasData: view.length > 0 };
      const count = clamp(Math.floor((right - left) / 105), 2, 8);
      for (let i = 0; i < count; i++) {
        const at = start + interval * Math.round(i * (visible - 1) / (count - 1));
        const x = xx(at);
        line(x, top, x, base, grid, [2, 5]);
        label(stamp(at).slice(5, interval >= DAY ? 10 : 16), x, h - 12, muted, !i ? "left" : i === count - 1 ? "right" : "center");
      }
      if (!view.length) {
        label(t[12], w / 2, h / 2, muted, "center");
        readout.textContent = details.textContent = "—";
        return;
      }
      const ticks = clamp(Math.floor((bottom - top) / 54), 3, 9);
      for (let i = 0; i <= ticks; i++) {
        const y = top + i * (bottom - top) / ticks;
        line(left, y, right, y, grid);
        label(short(price(y)), right + 6, y);
      }
      function trace(key, y, color, dash = [], daily = false) {
        let previous;
        for (const b of view) {
          if (b[key] === null) { previous = null; continue; }
          const x = xx(b.time), py = y(b[key]);
          if (previous && !b.gap && (!daily || Math.floor(b.time / DAY) === Math.floor(previous.time / DAY))) {
            line(xx(previous.time), y(previous[key]), x, py, color, dash);
          } else { ctx.fillStyle = color; ctx.fillRect(x - 1, py - 1, 2, 2); }
          previous = b;
        }
      }
      const bw = clamp(step * .61, 1, 20);
      if (lineOnly) trace("close", yy, ink);
      else for (const b of view) {
        const x = xx(b.time), rise = b.close >= b.open;
        const y = yy(Math.max(b.open, b.close)), height = Math.max(1, Math.abs(yy(b.open) - yy(b.close)));
        line(x, yy(b.high), x, yy(b.low), rise ? ink : muted);
        ctx.fillStyle = rise ? colors.backgroundColor : muted;
        ctx.fillRect(x - bw / 2, y, bw, height);
        ctx.strokeRect(x - bw / 2, y, bw, height);
      }
      for (const i of enabled) {
        const [, keys, dash] = series[i];
        keys.forEach((key, n) => trace(key, yy, n || i === 2 ? muted : ink, dash, i === 3));
        overlays[i].title = series[i][0] + " · " + keys.map(k => fmt(view.at(-1)[k])).join(" / ");
      }
      const panel = picker.value;
      const lines = panel === "macd" ? ["macd", "signal", "histogram"] : [panel];
      const samples = view.flatMap(b => lines.map(k => b[k])).filter(Number.isFinite);
      label(lower[panel], left, sub - 11);
      if (!samples.length) label("—", right + 6, sub);
      else {
        const min = samples.reduce((a, b) => Math.min(a, b), 0);
        const max = panel === "rsi14" ? 100 : samples.reduce((a, b) => Math.max(a, b), 0);
        const py = n => base - (n - min) / (max - min || 1) * (base - sub);
        line(left, py(0), right, py(0), grid);
        label(short(max), right + 6, sub);
        label(short(min), right + 6, base);
        if (panel === "rsi14") for (const n of [30, 70]) line(left, py(n), right, py(n), grid, [4, 5]);
        if (panel === "volume" || panel === "macd") for (const b of view) {
          const v = panel === "volume" ? b.volume : b.histogram;
          if (!v) continue;
          ctx.fillStyle = (panel === "volume" ? b.close >= b.open : v >= 0) ? ink : muted;
          ctx.fillRect(xx(b.time) - bw / 2, py(0), bw, py(v) - py(0));
        }
        if (panel !== "volume") trace(panel, py, ink);
        if (panel === "macd") trace("signal", py, muted, [5, 3]);
      }
      ctx.save();
      ctx.beginPath(); ctx.rect(left, top, right - left, bottom - top); ctx.clip();
      function drawMark(a, b) {
        if (b) line(xx(a.time), yy(a.price), xx(b.time), yy(b.price), ink);
        else line(left, yy(a.price), right, yy(a.price), ink, [6, 3]);
      }
      for (const mark of marks) drawMark(...mark);
      if (basis) line(xx(basis.time), top, xx(basis.time), bottom, ink, [3, 5]);
      if (first && hover) drawMark(first, { time: time(hover.x), price: price(hover.y) });
      ctx.restore();
      for (const [a, b] of marks) if (!b && yy(a.price) >= top && yy(a.price) <= bottom)
        label(short(a.price), left + 4, yy(a.price) - 7, ink);
      const cursor = hover ? time(hover.x) : view.at(-1).time;
      const chosen = view.find(b => b.time === cursor);
      const fields = [["UTC", stamp(cursor)]];
      if (hover) {
        line(xx(cursor), top, xx(cursor), base, muted, [3, 4]);
        if (hover.y >= top && hover.y <= bottom) {
          line(left, hover.y, right, hover.y, muted, [3, 4]);
          ctx.fillStyle = ink; ctx.fillRect(right + 2, hover.y - 9, w - right, 18);
          label(short(price(hover.y)), right + 6, hover.y, colors.backgroundColor);
          fields.push(["+", fmt(price(hover.y))]);
        }
      }
      if (chosen) {
        for (const key of ["open", "high", "low", "close"]) fields.push([key[0].toUpperCase(), fmt(chosen[key])]);
        fields.push(["V", fmt(chosen.volume) + " " + volumeUnit]);
        if (basis) fields.push(["Δ " + stamp(basis.time), fmt((chosen.close / basis.close - 1) * 100) + "%"]);
      } else fields.push(["", t[12]]);
      read(readout, fields);
      const data = [...enabled].map(i => [series[i][0], series[i][1].map(key => fmt(chosen?.[key])).join(" / ")]);
      data.push([lower[panel], lines.map(key => fmt(chosen?.[key])).join(" / ")]);
      read(details, data);
    }

    const coords = e => {
      const box = canvas.getBoundingClientRect();
      return { x: e.clientX - box.left, y: e.clientY - box.top };
    };
    canvas.onpointerdown = e => {
      if (e.button || drag || !layout) return;
      canvas.setPointerCapture(e.pointerId);
      hover = coords(e); drag = { id: e.pointerId, x: hover.x, y: hover.y, end, moved: false }; schedule();
    };
    canvas.onpointermove = e => {
      if (!layout || (drag && drag.id !== e.pointerId)) return;
      hover = coords(e);
      if (drag && (drag.moved || Math.hypot(hover.x - drag.x, hover.y - drag.y) > 5)) {
        drag.moved = true;
        end = drag.end - Math.round((hover.x - drag.x) / layout.step) * interval;
        constrain();
      }
      schedule();
    };
    canvas.onpointerup = e => {
      if (drag?.id !== e.pointerId) return;
      const tap = !drag.moved;
      drag = null;
      if (!tap || !tool || !layout?.hasData) return;
      const { x, y } = coords(e);
      if (x < layout.left || x > layout.right || y < layout.top || y > layout.bottom) return;
      const point = { time: layout.time(x), price: layout.price(y) };
      if (tool === 1) {
        const observed = bars.find(b => b.time === point.time);
        if (!observed) return;
        basis = observed;
      } else if (tool === 2) marks.push([point]);
      else if (!first) { first = point; schedule(); return; }
      else marks.push([first, point]);
      if (marks.length > 32) marks.shift();
      choose(0);
    };
    canvas.onlostpointercapture = canvas.onpointercancel = e => { if (drag?.id === e.pointerId) drag = null; };
    canvas.onpointerleave = () => { if (!drag) { hover = null; schedule(); } };
    canvas.addEventListener("wheel", e => {
      if (!layout || !e.deltaY) return;
      e.preventDefault();
      zoom(e.deltaY < 0 ? .8 : 1.25, clamp((coords(e).x - layout.left) / (layout.right - layout.left), 0, 1));
    }, { passive: false });
    canvas.onkeydown = e => {
      if (e.key === "+" || e.key === "=") zoom(.7);
      else if (e.key === "-") zoom(1.4);
      else if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        end += (e.key === "ArrowLeft" ? -1 : 1) * interval * Math.max(1, Math.floor(visible / 6));
        constrain(); schedule();
      } else if (e.key === "Home") reset();
      else return;
      e.preventDefault();
    };
    function update(rows) {
      if (disposed) return;
      const follow = end === latest();
      bars = build(rows, interval);
      if (basis) basis = bars.find(b => b.time === basis.time) || null;
      if (follow) end = latest();
      constrain(); schedule();
    }
    const observer = new ResizeObserver(schedule);
    function close() {
      if (disposed) return;
      disposed = true;
      observer.disconnect();
      cancelAnimationFrame(pending);
      dialog.close();
      dialog.remove();
      active = null;
    }
    dialog.addEventListener("close", close);
    dialog.addEventListener("keydown", e => e.stopPropagation());
    size();
    document.body.append(dialog);
    dialog.showModal();
    observer.observe(plot);
    reset();
    active = { update, close };
    return active;
  }

  return { build, open, csv };
});
