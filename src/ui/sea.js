// The sea behind the page and the creature in it. They follow what SeaDive is
// doing: calm at rest, deeper with every step of a job, a glow when it is done,
// and the real loudness of your voice and its own.
const Sea = (() => {
  const still = matchMedia('(prefers-reduced-motion: reduce)');
  const st = { think: 0, act: 0, talk: 0, hear: 0, level: 0, good: 0, bad: 0, deep: 0, ask: 0 }, want = { think: 0, talk: 0, hear: 0, deep: 0, ask: 0 };
  let meter = null, buf = null, queue = [], qAt = 0, mouse = [.5, .5], splash = 9;
  const loud = () => {
    if (queue.length) { const i = Math.floor((performance.now() - qAt) / 50); if (i < queue.length) return queue[i] / 100; queue = []; }
    if (meter) { buf = buf && buf.length === meter.fftSize ? buf : new Uint8Array(meter.fftSize); meter.getByteTimeDomainData(buf); let s = 0; for (const x of buf) s += ((x - 128) / 128) ** 2; return Math.min(1, Math.sqrt(s / buf.length) * 4); }
    return want.talk || want.hear ? .22 + .1 * Math.sin(performance.now() / 160) : 0;
  };

  // ---- the water: one small program on the graphics card, drawn at half size
  const canvas = document.getElementById('ocean');
  const VERT = 'attribute vec2 p;void main(){gl_Position=vec4(p,0.,1.);}';
  const FRAG = `precision mediump float;
uniform vec2 R;uniform float T,D,K,L,G,B,A;uniform vec2 M;
float h(vec2 p){p=fract(p*vec2(123.34,456.21));p+=dot(p,p+45.32);return fract(p.x*p.y);}
float n(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);return mix(mix(h(i),h(i+vec2(1,0)),f.x),mix(h(i+vec2(0,1)),h(i+vec2(1,1)),f.x),f.y);}
float caustic(vec2 p,float t){float c=0.;for(int i=0;i<3;i++){float f=float(i);p+=vec2(sin(p.y*1.7+t*.6+f),cos(p.x*1.5-t*.5+f*2.));c+=1./(.35+abs(sin(p.x+t*.3)+cos(p.y-t*.24))*3.2);}return c/8.;}
void main(){
 vec2 u=gl_FragCoord.xy/R;float a=R.x/R.y;vec2 p=vec2(u.x*a,u.y);
 float down=1.-u.y+D*.75;
 vec3 top=mix(vec3(.055,.36,.48),vec3(.02,.13,.24),D),low=vec3(.004,.022,.05);
 vec3 c=mix(top,low,smoothstep(-.1,1.15,down));
 vec2 s=vec2(p.x-.35*a+(M.x-.5)*.06,1.35-u.y);float an=atan(s.x,s.y);
 float ray=n(vec2(an*9.+T*.05,T*.09))*n(vec2(an*21.-T*.07,T*.05+4.));
 c+=vec3(.26,.86,.86)*pow(ray,1.6)*smoothstep(1.25,.1,down)*(1.-D*.55)*(.5+L*.8);
 float ca=caustic(p*5.+vec2(0,T*.05),T*(1.+K));
 c+=vec3(.2,.75,.72)*pow(ca,2.)*smoothstep(.42,-.05,down)*.3;
 for(int i=0;i<3;i++){float f=float(i),z=6.+f*5.;vec2 q=p*z+vec2(sin(T*.2+f)*.6+(M.x-.5)*(.5+f*.3),-T*(.10+K*.5+A*.8)*(1.+f*.4));
  vec2 id=floor(q),g=fract(q)-.5;float r=h(id+f*17.);vec2 o=vec2(h(id+3.1)-.5,h(id+7.7)-.5)*.7;
  float d=length(g-o),w=.5+.5*sin(T*(1.+r*2.)+r*40.);
  float on=step(.62,r);c+=on*w*mix(vec3(.45,.95,.9),vec3(.3,.7,1.),r)*smoothstep(.10-.02*f,0.,d)*(.22+D*.5+G*.9);
  if(i==0&&r>.9){float rr=.09+.9*(r-.9);c+=vec3(.6,1.,.98)*(smoothstep(.03,0.,abs(d-rr))*.2+smoothstep(.05,0.,length(g-o-vec2(-.35,.35)*rr))*.25);}}
 float wv=u.y-.055-.03*sin(p.x*3.+T*.35)-.018*sin(p.x*7.-T*.5)-L*.03;
 c=mix(c,vec3(.01,.06,.10),smoothstep(.006,0.,wv)*.75);
 c+=G*vec3(.10,.55,.45)*(1.-length(u-vec2(.5,.35))*1.1)*.5;c+=B*vec3(.45,.05,.09)*(1.-u.y)*.35;
 c+=(h(gl_FragCoord.xy+T)-.5)/160.;
 gl_FragColor=vec4(c,1.);}`;
  let gl = null, at = {}, W = 0, H = 0;
  const water = () => {
    try { gl = canvas.getContext('webgl', { alpha: false, antialias: false, powerPreference: 'low-power', preserveDrawingBuffer: false }); } catch { gl = null; }
    if (!gl) return;
    const sh = (t, s) => { const x = gl.createShader(t); gl.shaderSource(x, s); gl.compileShader(x); return x; };
    const p = gl.createProgram(); gl.attachShader(p, sh(gl.VERTEX_SHADER, VERT)); gl.attachShader(p, sh(gl.FRAGMENT_SHADER, FRAG)); gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) { gl = null; return; }
    gl.useProgram(p); gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer()); gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    const a = gl.getAttribLocation(p, 'p'); gl.enableVertexAttribArray(a); gl.vertexAttribPointer(a, 2, gl.FLOAT, false, 0, 0);
    for (const k of 'RTDKLGBAM') at[k] = gl.getUniformLocation(p, k);
  };
  canvas.addEventListener('webglcontextlost', (e) => { e.preventDefault(); gl = null; canvas.style.visibility = 'hidden'; });
  canvas.addEventListener('webglcontextrestored', () => { water(); size(); canvas.style.visibility = ''; });
  const size = () => {
    const k = .5 * Math.min(devicePixelRatio || 1, 1.5); W = Math.max(1, Math.round(innerWidth * k)); H = Math.max(1, Math.round(innerHeight * k));
    canvas.width = W; canvas.height = H; gl?.viewport(0, 0, W, H);
  };
  const drawWater = (t) => {
    if (!gl) return;
    gl.uniform2f(at.R, W, H); gl.uniform1f(at.T, t / 1000 % 4000); gl.uniform1f(at.D, st.deep); gl.uniform1f(at.K, st.think); gl.uniform1f(at.L, st.level);
    gl.uniform1f(at.G, st.good); gl.uniform1f(at.B, st.bad); gl.uniform1f(at.A, st.act); gl.uniform2f(at.M, mouse[0], mouse[1]); gl.drawArrays(gl.TRIANGLES, 0, 3);
  };

  // ---- the creature: the same one that lives in the floating bar
  const orbs = [];
  const drawOne = (c, t) => {
    const k = Math.min(devicePixelRatio || 1, 2), w = c.clientWidth; if (!w) return;
    if (c.width !== Math.round(w * k)) c.width = c.height = Math.round(w * k);
    const g = c.getContext('2d'), S = c.width / 100, s = t / 1000, bad = st.bad > .06, ask = st.ask > .5;
    const [hi, lo] = bad ? ['#ffb0b8', '#ce3e54'] : ask ? ['#ffe2a0', '#de8a28'] : ['#a6fff0', '#0e84b0'];
    const swim = .4 + st.think * 1.6 + st.act * 2, hop = splash < 1.2 ? -Math.abs(Math.sin(splash * 8)) * 12 * (1.2 - splash) : 0;
    g.setTransform(S, 0, 0, S, 0, 0); g.clearRect(0, 0, 100, 100);
    const x = 50, y = 48 + Math.sin(s * 1.3) * 2 + hop, r = 23 + st.level * 5;
    const halo = g.createRadialGradient(x, y, r * .5, x, y, 48); halo.addColorStop(0, hi + '66'); halo.addColorStop(1, hi + '00'); g.fillStyle = halo; g.fillRect(0, 0, 100, 100);
    // Soft arms that trail below it.
    g.lineCap = 'round';
    for (let i = -2; i <= 2; i++) {
      const a = Math.sin(s * (2 + swim) + i * .9), bx = x + i * 7.5; g.strokeStyle = lo; g.globalAlpha = .8 - Math.abs(i) * .12; g.lineWidth = 4.4 - Math.abs(i) * .5;
      g.beginPath(); g.moveTo(bx, y + r * .7); g.quadraticCurveTo(bx + a * 4, y + r + 8, bx + a * 7 + i * 2, y + r + 15 - Math.abs(i) * 2); g.stroke();
    }
    g.globalAlpha = 1;
    for (const d of [-1, 1]) {
      const f = Math.sin(s * (2.5 + swim * 3)) * 4; g.fillStyle = lo; g.beginPath(); g.moveTo(x + d * r * .74, y + 2);
      g.quadraticCurveTo(x + d * (r + 12), y - 5 + f * d, x + d * (r + 9), y + 11 + f * d); g.quadraticCurveTo(x + d * (r + 1), y + 13, x + d * r * .7, y + 10); g.fill();
    }
    const wob = .035 + st.level * .16 + st.think * .035, N = 10, P = [];
    for (let i = 0; i < N; i++) { const a = i / N * 6.28319, q = r * (1 + wob * (Math.sin(a * 2 + s * 2.3) * .6 + Math.sin(a * 3 - s * 1.7) * .4)); P.push([x + Math.cos(a) * q, y + Math.sin(a) * q * .97]); }
    const mid = (a, b) => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
    g.beginPath(); g.moveTo(...mid(P[N - 1], P[0])); for (let i = 0; i < N; i++) g.quadraticCurveTo(...P[i], ...mid(P[i], P[(i + 1) % N]));
    const body = g.createRadialGradient(x - r * .36, y - r * .46, r * .06, x, y, r * 1.25); body.addColorStop(0, '#f4fffd'); body.addColorStop(.28, hi); body.addColorStop(1, lo); g.fillStyle = body; g.fill();
    g.fillStyle = 'rgba(255,255,255,.55)'; g.beginPath(); g.ellipse(x - r * .42, y - r * .52, 4.2, 2.6, -.7, 0, 6.3); g.fill();
    // Eyes look at the pointer, or at the work.
    const b = c.getBoundingClientRect(), dx = mouse[0] * innerWidth - b.left - b.width / 2, dy = mouse[1] * innerHeight - b.top - b.height / 2, far = Math.hypot(dx, dy) || 1, l = Math.min(1, far / 160);
    const ex = st.think > .4 ? Math.sin(s * 1.3) * .7 : dx / far * l, ey = st.think > .4 ? .3 : dy / far * l, shut = s % 4.7 < .22 ? Math.sin(s % 4.7 / .22 * Math.PI) : 0, joy = splash < 3.5;
    g.fillStyle = g.strokeStyle = '#031c2e';
    for (const d of [-1, 1]) {
      const X = x + d * 8.4 + ex * 3.6, Y = y - 2 + ey * 3.2;
      if (joy) { g.lineWidth = 3; g.beginPath(); g.moveTo(X - 4.2, Y + 1.6); g.quadraticCurveTo(X, Y - 5.6, X + 4.2, Y + 1.6); g.stroke(); continue; }
      g.fillStyle = '#031c2e'; g.beginPath(); g.ellipse(X, Y, 3.7, Math.max(.7, 5.2 * (1 - shut)), 0, 0, 6.3); g.fill();
      if (shut < .3) { g.fillStyle = '#fff'; g.beginPath(); g.arc(X + 1.3, Y - 1.9, 1.5, 0, 6.3); g.fill(); }
    }
    const open = st.talk > .3 ? 1 + st.level * 7 : 0; g.fillStyle = '#031c2e'; g.lineWidth = 2.4; g.beginPath(); g.moveTo(x - 4.4, y + 8.6 + (bad ? 3 : 0)); g.quadraticCurveTo(x, y + (bad ? 6.4 : 13.4 + open), x + 4.4, y + 8.6 + (bad ? 3 : 0)); if (open) { g.closePath(); g.fill(); } g.stroke();
    if (splash < 1.3) for (let i = 0; i < 12; i++) { const a = i / 12 * 6.28 + .3, d = 24 + splash * (26 + i % 3 * 8); g.globalAlpha = Math.max(0, 1.3 - splash); g.fillStyle = '#7ffbe9'; g.beginPath(); g.arc(x + Math.cos(a) * d, y + Math.sin(a) * d + splash * splash * 16, 2.6 * (1.3 - splash) + .3, 0, 6.3); g.fill(); }
    g.globalAlpha = 1;
  };
  let last = 0;
  const frame = (t) => {
    if (still.matches) { size(); Object.assign(st, want); drawWater(9000); orbs.forEach(o => drawOne(o, 9000)); return; }
    requestAnimationFrame(frame);
    if (document.hidden) { last = t; return; }
    const lively = want.think || want.talk || want.hear || st.act > .05 || splash < 1.4 || Math.abs(st.deep - want.deep) > .01;
    if (t - last < (lively ? 15 : 31)) return; // 60 a second while something happens, 30 at rest
    const dt = Math.min(.1, (t - last) / 1000), e = (r) => 1 - Math.exp(-dt * r); last = t; splash += dt;
    for (const k of ['think', 'talk', 'hear', 'ask']) st[k] += (want[k] - st[k]) * e(5);
    st.deep += (want.deep - st.deep) * e(1.1); st.act *= Math.exp(-dt * 3.4); st.good *= Math.exp(-dt * .75); st.bad *= Math.exp(-dt * .5); st.level += (loud() - st.level) * e(18);
    if (!document.body.classList.contains('covered')) drawWater(t);
    for (const o of orbs) if (o.isConnected) drawOne(o, t);
  };
  addEventListener('resize', () => { size(); if (still.matches) frame(0); });
  addEventListener('pointermove', (e) => { mouse = [e.clientX / innerWidth, e.clientY / innerHeight]; }, { passive: true });
  addEventListener('DOMContentLoaded', () => { for (const id of ['orb', 'orb-big', 'orb-live']) { const c = document.getElementById(id); if (c) orbs.push(c); } });
  water(); size(); setTimeout(() => requestAnimationFrame(frame), 0);
  // A busy computer can refuse the water at first: ask again, else the plain blue stays.
  for (const ms of [1500, 6000]) setTimeout(() => { if (!gl && canvas.style.visibility !== 'hidden') { water(); size(); if (still.matches) frame(0); } }, ms);
  return {
    voice: (on, m) => { want.talk = on ? 1 : 0; meter = on ? m || null : null; },
    listen: (on, m) => { want.hear = on ? 1 : 0; meter = on ? m || null : null; },
    think: (on) => { want.think = on ? 1 : 0; }, act: () => { st.act = 1; }, ask: (on) => { want.ask = on ? 1 : 0; },
    // How far a job is: every step goes a little deeper, never to the very ground.
    dive: (steps) => { want.deep = steps ? 1 - Math.exp(-steps / 6) : 0; if (still.matches) setTimeout(() => frame(0)); },
    mood: (m) => { st[m] = 1; if (m === 'good') splash = 0; }, redraw: () => { if (still.matches) setTimeout(() => frame(0)); }, levels: (on, l) => { want.talk = on ? 1 : 0; queue = on ? l || [] : []; qAt = performance.now(); }, state: st,
  };
})();
