// Public quotes, never signing input. Rates are in sat / GNR, amounts in atomic units.
export const valid = x => Number.isSafeInteger(x) && x > 0;
export const rate = o => o.sats * 1e8 / o.gnr;
export const offerId = id => typeof id === "string" && /^[a-f0-9]{32}$/.test(id);
export function decimal(s, digits) {
  if (typeof s !== "string" || !/^\d{1,13}([.,]\d{1,8})?$/.test(s)) return null;
  const [whole,part=""] = s.split(/[.,]/);
  if (part.length > digits) return null;
  const x = Number(whole + part.padEnd(digits,"0"));
  return valid(x) ? x : null;
}

export function book(data,now) {
  if (!valid(data.now) || data.now < now-45 || data.now>now+15 ||
      !Array.isArray(data.offers) || !Array.isArray(data.trades) || !Array.isArray(data.pending)) throw Error("snapshot");
  const unique = new Set(), ids = new Set();
  const offers = data.offers.filter(o => o && offerId(o.id) && valid(o.gnr) && valid(o.sats)
    && ["buy_gnr","sell_gnr"].includes(o.side) && typeof o.online === "boolean"
    && valid(o.expires) && o.expires>now && valid(o.listed) && o.listed<=now+15);
  for (const o of offers) {
    if (ids.has(o.id)) throw Error("duplicate");
    ids.add(o.id);
  }
  const trades = data.trades.filter(t => {
    if (!t || !valid(t.at) || t.at>now+15 || !valid(t.gnr) || !valid(t.sats)
        || !/^[a-f0-9]{64}$/.test(t.tx) || unique.has(t.tx)) return false;
    unique.add(t.tx);
    return true;
  }).sort((a,b)=>a.at-b.at);
  const side = (name,sign) => offers.filter(o => o.side===name).sort((a,b)=>{
    const cross = BigInt(a.sats)*BigInt(b.gnr)-BigInt(b.sats)*BigInt(a.gnr);
    return Number(b.online)-Number(a.online) || (cross>0n ? sign : cross<0n ? -sign : 0)
      || a.listed-b.listed || a.id.localeCompare(b.id);
  });
  return {buy:side("sell_gnr",1), sell:side("buy_gnr",-1), trades};
}

// A whole order is an explicit alternative, never a partial fill or an
// automatic substitution. Respect the entered amount and exact price limit.
// The source book is sorted by best price first for the taker.
export function wholeAlternative(source,buying,want,limit,now) {
  if (!valid(now) || !valid(want) || want>2100000000000000 || (limit!==null && !valid(limit))) return null;
  return source.find(o=>{
    if (!o.online || !offerId(o.id) || !valid(o.expires) || o.expires<=now ||
        o.side!==(buying?"sell_gnr":"buy_gnr") || !valid(o.gnr) || o.gnr>want ||
        !valid(o.sats) || o.sats<10000 || o.sats>100000000000) return false;
    if (limit===null) return true;
    const quoted=BigInt(o.sats)*100000000000000n, bound=BigInt(limit)*BigInt(o.gnr);
    return buying ? quoted<=bound : quoted>=bound;
  })||null;
}

// Mirrors the wallet's Quick Swap part rounding. The wallet re-plans on fresh data.
export function preview(source,buying,want,scaled,band,limit) {
  if (!valid(want) || want>2100000000000000 || typeof scaled!=="bigint" || scaled<=0n ||
      ![10,20].includes(band) || (limit!==null && !valid(limit))) return null;
  const guard = scaled*BigInt(buying ? 100+band : 100-band);
  let left=want, sum=0;
  const parts=[];
  for (const o of source.filter(x=>x.online&&valid(x.min)&&x.min>=7680&&x.min<=x.gnr&&x.side===(buying?"sell_gnr":"buy_gnr")).sort((a,b)=>{
    const diff=BigInt(a.sats)*BigInt(b.gnr)-BigInt(b.sats)*BigInt(a.gnr);
    return diff === 0n ? b.gnr-a.gnr : (diff>0n?1:-1)*(buying?1:-1);
  })) {
    const g=Math.min(left,o.gnr), n=BigInt(o.sats)*BigInt(g), d=BigInt(o.gnr);
    const s=buying ? (n+d-1n)/d : n/d;
    if (!s || (g<o.gnr && (g<Math.max(7680,o.min)||s<10000n))) continue;
    // Compare the exact rounded payment, never the displayed USD price.
    const cost = s*100000000000000n;
    const worse = (a,b) => buying ? a>b : a<b;
    if (worse(cost*100n,guard*BigInt(g)) || (limit && worse(cost, BigInt(limit)*BigInt(g)))) continue;
    left-=g;
    sum+=Number(s);
    if(!valid(sum)) return null;
    parts.push({id:o.id,gnr:g,sats:Number(s)});
    if (!left || parts.length===3) break;
  }
  return left ? null : {gnr:want,sats:sum,parts};
}

// Presets are UTC buckets, including the current bucket. "All" means the
// available verified history in this snapshot (at most 2,000 trades).
export function chartWindow(days, interval, end, first) {
  if (![1,7,31,93,0].includes(days) || ![900,3600,14400,86400].includes(interval)) throw Error("range");
  const count=days?days*86400/interval:Math.max(1,1+Math.floor((end-(first??end))/interval));
  return {count, start:end-(count-1)*interval};
}

export function candles(rows, interval) {
  const groups = new Map();
  for (const t of rows) {
    const at=Math.floor(t.at/interval)*interval, p=rate(t);
    const r=groups.get(at) || {at,o:p,h:p,l:p,c:p,v:0,n:0};
    r.h=Math.max(p,r.h);r.l=Math.min(p,r.l);r.c=p;r.v+=t.gnr;r.n++;
    groups.set(at,r);
  }
  return [...groups.values()];
}

// Offer drafts contain two integer amounts, never a floating point payment.
// Only derive the other amount when the user has explicitly set a unit price.
// At a fractional satoshi a bid rounds down, an ask rounds up. With a fixed
// BTC total a buyer must receive at least the requested value (and vice versa).
const SCALE=100000000000000n; // 8 GNR decimals × 6 sat/GNR decimals
export function makerPair(side,anchor,gnr,sats,price) {
  if(!["buy","sell"].includes(side)||!["gnr","btc"].includes(anchor))return null;
  if(price!==null){
    const base=anchor==="gnr"?gnr:sats;
    // A book shortcut retains the listed ratio, including repeating decimals.
    const exact=valid(price?.gnr)&&valid(price?.sats);
    if(!valid(base)||(!exact&&!valid(price)))return null;
    const byQty=anchor==="gnr";
    const a=exact?BigInt(price.sats):BigInt(price);
    const b=exact?BigInt(price.gnr):SCALE;
    const numerator=BigInt(base)*(byQty?a:b);
    const denominator=byQty?b:a;
    const up=byQty?side==="sell":side==="buy";
    const other=Number((numerator+(up?denominator-1n:0n))/denominator);
    if(byQty)sats=other;else gnr=other;
  }
  return valid(gnr)&&valid(sats)?{gnr,sats}:null;
}
export function makerAllowed(q,side,cap=null) {
  return !!q && ["buy","sell"].includes(side) && valid(q.gnr) && valid(q.sats) &&
    q.gnr>=5121 && q.gnr<=2100000000000000 && q.sats>=10000 && q.sats<=100000000000 &&
    (cap===null || (valid(cap) && (side==="buy"?q.sats:q.gnr)<=cap));
}
export function makerCap(balance,reserve,percent=100) {
  if(!valid(balance)||!Number.isSafeInteger(reserve)||reserve<0||reserve>=balance||
    ![25,50,75,100].includes(percent))return 0;
  return Number(BigInt(balance-reserve)*BigInt(percent)/100n);
}
export function amountString(n,digits=8){
  if(!valid(n))return "";
  const s=String(n).padStart(digits+1,"0"),f=s.slice(-digits).replace(/0+$/,"");
  return s.slice(0,-digits)+(f?"."+f:"");
}
