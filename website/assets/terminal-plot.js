// Sparse markets have empty intervals. Do not interpolate close, volume or execution time.
export function plot({canvas, bars, depth, prices, end, interval, scale, hover, setReadout, label, t, timestamp, qty}) {
  const ctx=canvas.getContext("2d"), w=canvas.clientWidth,h=canvas.clientHeight;
  if(!ctx || w<110 || h<110) return;
  const dpr=Math.min(2,window.devicePixelRatio||1);
  canvas.width=Math.round(w*dpr);canvas.height=Math.round(h*dpr);
  ctx.scale(dpr,dpr);
  const style=getComputedStyle(canvas);
  const [up,down,dim,grid,ink]=["--up","--down","--text-secondary","--line","--text-primary"].map(c=>style.getPropertyValue(c).trim());
  ctx.font='11px "Inter",sans-serif';
  const line=(x,y,a,b,color=grid,width=1)=>{
    ctx.beginPath();ctx.strokeStyle=color;ctx.lineWidth=width;
    ctx.moveTo(x,y);ctx.lineTo(a,b);ctx.stroke();
  };
  function text(s,x,y,color=dim,align="left") {
    ctx.textAlign=align;ctx.fillStyle=color;ctx.fillText(s,x,y);
  }
  const right=w-(scale?84:69), top=14, bottom=h-30;
  function empty() {
    setReadout("","");
    text(t("noData"),w/2,h/2,dim,"center");
  }
  if (depth) {
    const lines=prices.map(list=>{
      let total=0;
      return list.filter(o=>o.online).map(o=>({p:o.sats*1e8/o.gnr,qty:total+=o.gnr}));
    });
    const entries=lines.flat();
    if (!entries.length) return empty();
    const low=Math.min(...entries.map(d=>d.p)),high=Math.max(...entries.map(d=>d.p));
    const max=Math.max(...entries.map(d=>d.qty));
    const x=p=>6+(right-12)*(Math.log(p/low)/(Math.log(high/low)||1));
    const y=v=>bottom-(bottom-top)*v/max;
    for(let i=0;i<=4;i++){
      const v=max*i/4;
      line(0,y(v),right,y(v));text(qty(Math.round(v)),right+5,y(v)+3);
    }
    for (const [i,list] of lines.entries()) {
      if (!list.length) continue;
      const c=i?down:up;
      const first=x(list[0].p);
      ctx.beginPath();ctx.moveTo(first,bottom);
      let last=bottom;
      for(const pt of list){ctx.lineTo(x(pt.p),last);last=y(pt.qty);ctx.lineTo(x(pt.p),last)}
      ctx.strokeStyle=c;ctx.lineWidth=1.65;ctx.stroke();
      ctx.lineTo(x(list.at(-1).p),bottom);ctx.closePath();
      ctx.fillStyle=c;ctx.globalAlpha=.12;ctx.fill();ctx.globalAlpha=1;
    }
    text(label(low),2,h-7); text(label(high),right,h-7,dim,"right");
    text("GNR",right+6,h-8);
    const active=hover && entries.reduce((a,b)=>Math.abs(x(a.p)-hover.x)<Math.abs(x(b.p)-hover.x)?a:b);
    if(active) line(x(active.p),top,x(active.p),bottom,dim);
    setReadout(t("depthInfo"),active?label(active.p)+" · "+qty(active.qty)+" GNR":"");
    return;
  }
  const count=Math.max(12,Math.floor(right/Math.max(7,interval===86400?right/31:8)));
  const start=end-(count-1)*interval;
  const rows=bars.filter(r=>r.at>=start&&r.at<=end);
  if (!rows.length) return empty();
  const hi=Math.max(...rows.map(r=>r.h)),lo=Math.min(...rows.map(r=>r.l));
  const pad=(hi-lo)*.09||hi*.04,min=Math.max(0,lo-pad),max=hi+pad;
  const highVol=Math.max(...rows.map(r=>r.v));
  const ph=(bottom-top)*.79, step=right/count;
  const x=r=>step*((r.at-start)/interval+.5),y=p=>top+(max-p)*ph/(max-min);
  const levels=h>300?5:4;
  for(let i=0;i<=levels;i++){
    const p=min+(max-min)*i/levels;
    line(0,y(p),right,y(p));if(Math.abs(y(p)-y(rows.at(-1).c))>=18)text(label(p),w-3,y(p)+4,dim,"right");
  }
  for(let j=0;j<count;j+=Math.ceil(count/(w<480?3:5))){
    const at=start+interval*j, pos=step*(j+.5);
    line(pos,top,pos,bottom);
    const date=new Date(at*1000).toISOString();
    text(interval>=86400?date.slice(5,10):date.slice(5,16).replace("T"," "),Math.max(pos,2),h-7);
  }
  line(0,bottom,right,bottom);
  for(const r of rows){
    const pos=x(r), color=r.c>r.o?up:r.c<r.o?down:ink;
    const bw=Math.max(2,Math.min(step*.68,16));
    line(pos,y(r.h),pos,y(r.l),color,1.25);
    ctx.fillStyle=color;
    ctx.fillRect(pos-bw/2,Math.min(y(r.o),y(r.c))-1,bw,Math.max(2,Math.abs(y(r.o)-y(r.c))));
    ctx.globalAlpha=.38;
    const vol=Math.max(1,(bottom-top-ph)*.82*r.v/highVol);
    ctx.fillRect(pos-bw/2,bottom-vol,bw,vol);ctx.globalAlpha=1;
  }
  const last=rows.at(-1);
  ctx.setLineDash([3,4]);line(x(last),y(last.c),right,y(last.c),dim);
  ctx.setLineDash([]);
  ctx.fillStyle=ink;
  ctx.fillRect(right+1,y(last.c)-10,w-right,20);
  text(label(last.c),w-3,y(last.c)+4,style.getPropertyValue("--bg-app"),"right");
  const active=hover?rows.reduce((a,b)=>Math.abs(x(a)-hover.x)<Math.abs(x(b)-hover.x)?a:b):last;
  if(hover) {
    ctx.setLineDash([3,3]);line(x(active),top,x(active),bottom,dim);line(0,y(active.c),right,y(active.c),dim);ctx.setLineDash([]);
  }
  setReadout(["o","h","l","c"].map(k=>k.toUpperCase()+" "+label(active[k])).join("   "),
    hover?timestamp(active.at)+" UTC\n"+qty(active.v)+" GNR · "+active.n+" "+t("swaps"):"");
}
