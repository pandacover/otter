// @ts-nocheck
// Original, procedural sample for the throwaway viewport.
export function avatar(T) {
  const root = new T.Group()
  const ink = 0x222337, rubber = 0x34364c, shell = 0xe9edff, pearl = 0xfff8f2
  const skin = 0xffd7bd, gold = 0xffab3c, trim = 0x686883
  const group = (p, name, x=0,y=0,z=0) => {
    const g = new T.Group()
    p.add(g)
    g.name = name
    g.position.set(x,y,z)
    return g
  }
  const palette = new Map()
  const part = (p,geo,c,x=0,y=0,z=0) => {
    if(!c.isMaterial && !palette.has(c))palette.set(c,new T.MeshStandardMaterial({color:c,roughness:.64}))
    const m = new T.Mesh(geo, c.isMaterial ? c : palette.get(c))
    p.add(m)
    m.position.set(x,y,z)
    return m
  }
  const ball = (p,c,x,y,z,a,b,d) => {
    const m = part(p,new T.SphereGeometry(1,36,24),c,x,y,z)
    m.scale.set(a,b,d)
    return m
  }
  const box = (p,c,x,y,z,a,b,d) => part(p,new T.BoxGeometry(a,b,d),c,x,y,z)
  const cord = (p,c,r,...pts) => part(p,new T.TubeGeometry(new T.CatmullRomCurve3(pts.map(q=>new T.Vector3(...q))),32,r,10),c)
  // Rings from bottom to top, with optional center offsets.
  function loft(p,c,rings) {
    const pos=[],idx=[], n=48
    rings.forEach(([y,w,d,x=0,z=0],i)=>{
      for(let j=0;j<n;j++) {
        const f=j/n*Math.PI*2
        pos.push(x+w*Math.sin(f),y,z+d*Math.cos(f))
        const a=i*n+j,b=i*n+(j+1)%n
        if(i) idx.push(a-n,b-n,a,a,b-n,b)
      }
    })
    const geo=new T.BufferGeometry()
    geo.setAttribute('position',new T.Float32BufferAttribute(pos,3))
    geo.setIndex(idx)
    geo.computeVertexNormals()
    return part(p,geo,c)
  }
  const head=group(root,'',0,2.81,0)
  const face=group(head,'Face'), hair=group(head,'Hair'), phones=group(head,'Headset')
  const jacket=group(root,'Jacket'), base=group(root,'Base layer'), boots=group(root,'Boots')
  const orange = new T.MeshStandardMaterial({color:0xff681c,roughness:.71})
  const mint = new T.MeshBasicMaterial({color:0x70ffe2})
  const canvas=document.createElement('canvas')
  canvas.width=2048
  canvas.height=1024
  const ctx=canvas.getContext('2d')
  ctx.fillStyle='#ffdac7'
  ctx.fillRect(0,0,2048,1024)
  const oval=(x,y,w,h,c)=>{
    ctx.fillStyle=c
    ctx.beginPath()
    ctx.ellipse(x,y,w,h,0,0,Math.PI*2)
    ctx.fill()
  }
  ctx.translate(1024,512)
  ctx.lineCap='round'
  for(const s of [-1,1]) {
    ctx.save()
    ctx.scale(s,1)
    const blush=ctx.createRadialGradient(190,116,2,190,116,80)
    blush.addColorStop(0,'#ff778197')
    blush.addColorStop(1,'#ff8b9900')
    oval(190,116,85,61,blush)
    oval(134,37,78,78,'#fff9f7')
    oval(129,38,58,76,'#272439')
    const iris=ctx.createLinearGradient(0,0,0,108)
    iris.addColorStop(0,'#191c36')
    iris.addColorStop(.6,'#13637a')
    iris.addColorStop(1,'#46ffdb')
    oval(129,36,52,71,iris)
    oval(128,28,26,55,'#12192e')
    oval(105,-2,17,19,'#fff')
    oval(158,66,9,10,'#cdfff8')
    oval(121,88,14,5,'#a5ffed')
    ctx.fillStyle='#211b33'
    ctx.beginPath()
    ctx.moveTo(55,9)
    ctx.bezierCurveTo(76,-72,155,-68,197,-31)
    ctx.lineTo(240,-46)
    ctx.lineTo(213,-13)
    ctx.lineTo(233,-19)
    ctx.lineTo(205,16)
    ctx.bezierCurveTo(177,-37,97,-44,55,9)
    ctx.fill()
    ctx.strokeStyle='#48334f'
    ctx.lineWidth=9
    ctx.beginPath()
    ctx.moveTo(72,-94)
    ctx.quadraticCurveTo(133,-132,190,-109)
    ctx.stroke()
    ctx.restore()
  }
  ctx.strokeStyle='#923e44'
  ctx.lineWidth=6
  ctx.beginPath()
  ctx.moveTo(-35,186)
  ctx.quadraticCurveTo(0,209,35,186)
  ctx.stroke()
  oval(0,121,6,4,'#e5937e')
  const map=new T.CanvasTexture(canvas)
  map.colorSpace=T.SRGBColorSpace
  map.anisotropy=8
  const skull=ball(face,new T.MeshStandardMaterial({map,roughness:.93}),0,0,.018,.65,.66,.61)
  skull.rotation.y=-Math.PI/2
  ball(hair,shell,0,.08,-.185,.755,.751,.652)
  ball(hair,pearl,0,.34,-.03,.723,.533,.697)
  for(const s of [-1,1]) {
    for(let i=0;i<5;i++){
      const a=i*.37
      const x=s*Math.cos(a), z=-Math.sin(a)
      loft(hair,i%2?shell:0xd8dff7,[
        [-.95+.09*i,.002,.002,.89*x,.79*z-.12],
        [-.77+.07*i,.125,.12,.68*x,.64*z-.1],
        [-.48,.213,.215,.578*x,.55*z-.12],
        [.15,.23,.25,.53*x,.51*z-.095],[.55,.09,.09,.42*x,.44*z]])
    }
    loft(hair,pearl,[[-.69,.001,.001,s*.49,.408],[-.49,.068,.072,s*.575,.38],[-.11,.106,.115,s*.607,.35],[.27,.156,.182,s*.56,.312],[.6,.11,.11,s*.4,.245]])
    loft(hair,shell,[[-.51,.002,.002,s*.667,.39],[-.16,.076,.085,s*.648,.318],[.26,.098,.112,s*.597,.31],[.48,.066,.09,s*.52,.23]])
    const ear=group(phones,'',s*.731,.007,-.045)
    const disc=(x,r,w,c)=>{
      const m=part(ear,new T.CylinderGeometry(r,r,w,64),c,s*x,0,0)
      m.rotation.z=Math.PI/2
    }
    disc(0,.317,.143,ink)
    disc(.079,.291,.07,rubber)
    disc(.119,.246,.04,orange)
    disc(.144,.208,.03,ink)
    disc(.161,.149,.02,trim)
    disc(.174,.138,.02,ink)
    for(let j=-1;j<=1;j++)box(ear,mint,s*.19,0,j*.044,.01,j===0?.127:.074,.02)
    box(ear,rubber,0,.312,0,.127,.155,.128)
    box(ear,orange,s*.07,.312,0,.026,.115,.073)
  }
  cord(phones,ink,.062,[-.75,.19,-.07],[-.637,.635,-.12],[0,.905,-.12],[.637,.635,-.12],[.75,.19,-.07])
  cord(phones,trim,.027,[-.75,.19,-.01],[-.637,.635,-.055],[0,.905,-.055],[.637,.635,-.055],[.75,.19,-.01])
  // Soft swept fringe.
  for (const [x,y,dir,w] of [[-.57,.02,-1,.14],[.56,-.04,1,.15],[-.39,.14,-1,.152],[.31,.19,1,.17],[.118,.064,1,.17],[-.142,.12,-1,.142],[-.024,-.058,-1,.11]]) {
    const z=.653-x*x*.68
    loft(hair,pearl,[[y,.001,.001,x,z],[y+.115,w*.51,.068,x-dir*.027,z+.006],
      [.365,w,.118,x*.8,z-.02],[.57,w*1.15,.15,x*.65,z-.15],[.75,w*.8,.103,x*.38,z-.36],[.833,.016,.02,x*.29,.107]])
  }
  for(const j of [0,1]) {
    const clip=box(hair,j?orange:ink,.493,.285+j*.079,.536,.238,.039,.039)
    clip.rotation.set(.23,.59,-.38)
  }
  cord(hair,pearl,.026,[.14,.767,.2],[.17,.976,.15],[.04,1.025,.147],[-.041,.94,.158])
  ball(face,skin,0,-.72,0,.169,.223,.17)
  loft(base,ink,[[1.07,.026,.03],[1.13,.325,.198],[1.38,.348,.224],[1.7,.277,.203],[2,.306,.177],[2.14,.156,.156]])
  loft(jacket,orange,[[1.215,.366,.235],[1.31,.462,.29],[1.43,.478,.3],[1.605,.414,.273],[1.86,.434,.245],[1.994,.415,.207],[2.075,.235,.171]])
  loft(jacket,rubber,[[1.178,.362,.241],[1.25,.403,.266],[1.285,.429,.273]])
  ball(jacket,orange,0,1.999,-.11,.542,.248,.414)
  ball(jacket,ink,0,2.061,-.067,.43,.178,.349)
  cord(jacket,ink,.033,[0,1.198,.25],[0,1.445,.299],[0,1.698,.265],[0,1.942,.257],[0,2.12,.256])
  box(jacket,shell,0,1.903,.302,.036,.107,.026)
  const arms=[]
  for(const s of [-1,1]){
    const arm=group(jacket,'',s*.435,1.932,0)
    arms.push(arm)
    arm.rotation.z=s*.245
    ball(arm,skin,0,-.947,.045,.106,.158,.113)
    ball(arm,skin,-s*.085,-.918,.107,.056,.089,.052)
    loft(arm,ink,[[-.891,.111,.123],[-.778,.135,.144],[-.739,.17,.177]])
    loft(arm,orange,[[-.79,.127,.143],[-.711,.209,.208],[-.605,.216,.207],[-.531,.185,.196],[-.42,.212,.214],[-.11,.19,.19],[.011,.181,.181],[.115,.136,.136],[.157,.002,.002]])
    loft(arm,ink,[[-.379,.212,.215],[-.26,.207,.209]])
    box(arm,pearl,0,-.322,.215,.114,.028,.012)
    cord(jacket,orange,.067,[s*.047,1.935,.257],[s*.165,2.076,.286],[s*.354,2.164,.156],[s*.43,2.134,-.04])
    cord(jacket,rubber,.017,[s*.147,2.068,.329],[s*.156,1.914,.276],[s*.19,1.74,.261])
    box(jacket,pearl,s*.19,1.735,.261,.035,.071,.034)
    cord(jacket,ink,.017,[s*.168,1.38,.287],[s*.267,1.45,.248],[s*.34,1.536,.18])
    const leg=group(base,'',s*.187,1.22,0)
    leg.rotation.z=s*.061
    loft(leg,ink,[[-.999,.11,.11],[-.551,.127,.127],[-.314,.15,.15],[-.274,.182,.184],[0,.18,.184]])
    loft(leg,rubber,[[-.364,.163,.172],[-.178,.188,.187],[0,.19,.184]])
    const foot=group(boots,'',s*.24,0,0)
    foot.rotation.y=s*.14
    loft(foot,ink,[[.025,.01,.01],[.032,.189,.281,0,.061],[.132,.191,.287,0,.061],[.219,.167,.241,0,.047],[.303,.147,.156],[.413,.159,.162],[.42,.001,.001]])
    loft(foot,shell,[[.047,.193,.287,0,.061],[.114,.194,.29,0,.061]])
    loft(foot,orange,[[.32,.155,.163],[.371,.162,.166]])
    for(const y of [.2,.245])box(foot,trim,0,y,.246-(y-.2)*1.8,.151,.024,.045)
  }
  return {root,orange,head,arms}
}
