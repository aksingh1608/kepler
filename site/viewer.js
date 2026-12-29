// Kepler's local WebGL viewer. MIT, Aryan Kumar Singh.
// Coordinates are millimetres. Y is up, Z points toward the front.
const transforms = [
  (x,y,z)=>[-x,z,y],                         // case, speaker at left
  (x,y,z)=>[x,77.4-z,y],                     // lid, posts below the top
  (x,y,z)=>[-x,68.6+z,37+y],                 // pan disc
  (x,y,z)=>[-y,133.1-x,99.7-z],              // tilt axis through the side plates
  (x,y,z)=>[x,64+z,y-30],
  (x,y,z)=>[-x,4.4+z,37+y],
  (x,y,z)=>[-40-x,4.4+z,39+y],
  (x,y,z)=>[-30-x,31+y,69-z]
]
const ink=[.17,.18,.20],orange=[1,.43,.075],white=[.86,.85,.81]
const surfaces = [ink,orange,orange,ink,orange,ink,white,white]
const groups = [0,0,3,3,1,3,4,5]

export async function createViewer(canvas) {
  const response=await fetch('./assets/parts.bin')
  if(!response.ok) throw Error('Model unavailable')
  const data=await response.arrayBuffer(), view=new DataView(data)
  const gl=canvas.getContext('webgl',{antialias:true,alpha:true})
  if(!gl) throw Error('WebGL unavailable')
  const program=gl.createProgram()
  function shader(type,source) {
    const s=gl.createShader(type)
    gl.shaderSource(s,source)
    gl.compileShader(s)
    if(!gl.getShaderParameter(s,gl.COMPILE_STATUS)) throw Error(gl.getShaderInfoLog(s))
    gl.attachShader(program,s)
  }
  shader(gl.VERTEX_SHADER,`
    attribute vec3 pos,normal,base;
    attribute float group;
    uniform mat3 rotation;
    uniform vec2 scale;
    uniform float selection;
    varying vec3 color;
    void main(){
      vec3 p=rotation*(pos-vec3(0.,77.,13.));
      gl_Position=vec4(p.xy*scale,-p.z/400.,1.);
      vec3 n=rotation*normal;
      float sun=max(0.,dot(n,normalize(vec3(-.6,.9,.42))));
      float spec=pow(max(0.,dot(n,normalize(vec3(-.35,.52,1.)))),22.);
      float rim=pow(1.-abs(n.z),3.);
      color=base*(.55+.58*sun+.13*n.y)+vec3(.18*spec+.105*rim);
      if (abs(group-selection)<.01 && group>.5)
        color=mix(color,vec3(.1,.88,.79),.23+.54*rim);
    }`)
  shader(gl.FRAGMENT_SHADER,`precision mediump float;
    varying vec3 color;
    void main(){gl_FragColor=vec4(color,1.); }`)
  gl.linkProgram(program)
  if(!gl.getProgramParameter(program,gl.LINK_STATUS)) throw Error('WebGL link failed')
  gl.useProgram(program)
  const output=[], ranges=[]
  function part(group,color,build) {
    const start=output.length/10
    function triangle(a,b,c) {
      const [x,y,z]=b.map((v,i)=>v-a[i]),[u,v,w]=c.map((v,i)=>v-a[i])
      const n=[y*w-z*v,z*u-x*w,x*v-y*u],len=Math.hypot(...n)
      if(!len)return
      const normal=n.map(k=>k/len)
      for(const point of [a,b,c])output.push(...point,...normal,...color,group)
    }
    build(triangle)
    ranges.push({group,start,count:output.length/10-start})
  }
  let offset=0
  transforms.forEach((transform,i)=>{
    const size=view.getUint32(offset,true),count=view.getUint32(offset+4,true)
    offset+=8
    const points=[]
    for(let k=0;k<size;k++){
      points.push(transform(...[0,2,4].map(d=>view.getInt16(offset+d,true)/100)))
      offset+=6
    }
    part(groups[i],surfaces[i],tri=>{
      for(let k=0;k<count;k+=3){
        tri(...[0,2,4].map(d=>points[view.getUint16(offset+d,true)]))
        offset+=6
      }
    })
  })
  // Bought components are simplified. Sweep a rounded rectangle along Z.
  function body(group,c,x,y,z,width,height,depth,r,vertical=false) {
    part(group,c,tri=>{
      const ring=[]
      function p(u,v,w){return vertical?[x+u,y+w,z-v]:[x+u,y+v,z+w]}
      for(let k=0;k<4;k++)for(let j=0;j<=10;j++){
        const a=(k+j/10)*Math.PI/2
        ring.push([(k===0||k===3?1:-1)*(width/2-r)+r*Math.cos(a),
                   (k<2?1:-1)*(height/2-r)+r*Math.sin(a)])
      }
      const d=depth/2
      ring.forEach((q,i)=>{
        const t=ring[(i+1)%ring.length],a=p(...q,d),b=p(...t,d),e=p(...q,-d),f=p(...t,-d)
        tri(p(0,0,d),a,b);tri(p(0,0,-d),f,e);tri(a,e,f);tri(f,b,a)
      })
    })
  }
  const dark=[.065,.075,.09],metal=[.36,.41,.45],glass=[.085,.14,.19]
  body(3,ink,0,107,37,35,43,21,3)
  body(3,metal,0,85,37,23,23,7,11.5,true)
  body(2,ink,0,128,84,114,29,26,8)
  body(2,dark,0,128,99,106,24,4,12)
  for(const [x,r] of [[-42,8],[-22,5],[2,4],[22,5],[42,8]]) {
    body(2,metal,x,128,101.5,r*2,r*2,1.4,r)
    body(2,glass,x,128,102.2,r*1.72,r*1.72,1.1,r*.86)
    body(2,dark,x,128,102.9,r,r,1,r*.5)
    body(2,[.64,.8,.92],x-r*.34,128+r*.33,103.6,r*.31,r*.31,.5,r*.155)
  }
  body(6,[.9,.61,.22],0,149.6,94,10,10,16,5)
  body(6,dark,0,149.6,102.4,4,4,1,2)
  body(5,dark,-30,31,62,27,27,14,13.5)
  body(1,[.1,.38,.28],0,70,-30,70,70,2,35,true)
  body(4,[.075,.32,.22],0,14,-28,100,3,81,1)
  body(4,ink,0,28,-27,64,23,50,2)
  for(let i=-3;i<=3;i++)body(4,metal,i*9,40,-27,3,4,47,1)
  for(const x of [-35,-12,11,34])body(4,metal,x,22,-65,17,15,13,1)
  gl.bindBuffer(gl.ARRAY_BUFFER,gl.createBuffer())
  gl.bufferData(gl.ARRAY_BUFFER,new Float32Array(output),gl.STATIC_DRAW)
  for(const [name,n,start] of [['pos',3,0],['normal',3,3],['base',3,6],['group',1,9]]){
    const location=gl.getAttribLocation(program,name)
    gl.enableVertexAttribArray(location)
    gl.vertexAttribPointer(location,n,gl.FLOAT,false,40,start*4)
  }
  const uniform=name=>gl.getUniformLocation(program,name)
  gl.enable(gl.DEPTH_TEST)
  return function draw(yaw,pitch,zoom,selected) {
    const w=canvas.clientWidth,h=canvas.clientHeight,dpr=Math.min(devicePixelRatio,2)
    if(canvas.width!==Math.round(w*dpr)||canvas.height!==Math.round(h*dpr)){
      canvas.width=Math.round(w*dpr);canvas.height=Math.round(h*dpr)
    }
    gl.viewport(0,0,canvas.width,canvas.height)
    gl.clear(gl.COLOR_BUFFER_BIT|gl.DEPTH_BUFFER_BIT)
    const s=Math.sin(yaw),c=Math.cos(yaw),a=Math.sin(pitch),b=Math.cos(pitch)
    const scale=Math.min(w/315,h/247)*zoom
    gl.uniform2f(uniform('scale'),2*scale/w,2*scale/h)
    gl.uniform1f(uniform('selection'),selected)
    gl.uniformMatrix3fv(uniform('rotation'),false,[c,s*a,-s*b,0,b,a,s,-c*a,c*b])
    gl.drawArrays(gl.TRIANGLES,0,output.length/10)
    // Show enclosed parts through the shell when selected.
    if([1,4,5].includes(selected)){
      gl.clear(gl.DEPTH_BUFFER_BIT)
      for(const r of ranges)if(r.group===selected)gl.drawArrays(gl.TRIANGLES,r.start,r.count)
    }
    return ([x,y,z])=>[w/2+scale*(c*x+s*(z-13)),h/2-scale*(s*a*x+b*(y-77)-c*a*(z-13))]
  }
}

