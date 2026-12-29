import {createViewer} from './viewer.js'
const $=s=>document.querySelector(s)
const canvas=$('canvas'),stage=$('#stage'),svg=$('#wires')
const reduced=matchMedia('(prefers-reduced-motion: reduce)')
const parts=[
  ['Microphones',[0,77,-30],'ears · kepler','Silero finds speech on the Jetson. OpenAI transcribes each idle clip so the robot can check for its name.',['Four microphones','Speech detection','Cloud transcription'],0,26],
  ['Depth camera',[38,128,103],'eyes · kepler-core','The Orbbec Gemini 335 captures colour and depth. The Jetson aligns the two pictures and finds people.',['Colour + depth','Person detector','Local tracker'],1,29],
  ['Moving head',[-21,128,40],'neck · kepler-core','Two servos turn and tilt the camera. The controller checks feedback and limits each movement.',['Tracked position','Angle limits','Pan + tilt'],0,8],
  ['Jetson',[0,23,-32],'kepler · kepler-core','The Jetson runs perception and coordinates voice and motion. It handles requests to look or search and sends pictures for detailed questions.',['Camera frames','Local tools','Cloud picture analysis'],1,77],
  ['Speaker',[-30,32,72],'mouth · kepler-openai','The microphone board provides the audio output. An amplifier drives a 27 mm speaker behind the front slots.',['Live voice','Audio playback','Amplifier'],0,75],
  ['Laser',[0,150,103],'kepler · laser','The supervised pointer uses a calibrated offset and depth. The ESP32 controls the switch. Software cannot verify the entire beam path.',['Point request','Local checks','ESP32 switch'],1,9]
]
let yaw=.56,pitch=.33,zoom=1,selected=2,auto=!reduced.matches,draw,dirty=true
function playing(value){
  auto=value
  $('#pause').textContent=auto?'Pause':'Rotate'
}
function select(i){
  selected=i+1
  const [name,,crate,text,steps]=parts[i]
  $('#number').textContent='Part 0'+selected+' / 06'
  $('#part').textContent=name
  $('#description').textContent=text
  $('code').textContent=crate
  $('.path').replaceChildren(...steps.map(step=>{
    const d=document.createElement('div');d.textContent=step;return d
  }))
  buttons.forEach((b,j)=>b.setAttribute('aria-pressed',j===i))
  dirty=true
}
const buttons=parts.map(([name,,,,,right,top],i)=>{
  const button=document.createElement('button')
  button.textContent=name
  button.style[right?'right':'left']='3%'
  button.style.top=top+'%'
  button.onclick=()=>select(i)
  $('#labels').append(button)
  return button
})
const ns='http://www.w3.org/2000/svg'
function shape(type,attrs){
  const el=document.createElementNS(ns,type)
  for(const [k,v] of Object.entries(attrs))el.setAttribute(k,v)
  svg.append(el)
  return el
}
const lines=parts.map(()=>[shape('path',{fill:'none'}),shape('circle',{r:4,stroke:'white'})])
const route=shape('path',{class:'flow',fill:'none',stroke:'#008779','stroke-width':2})
function render(){
  const w=stage.clientWidth,h=stage.clientHeight
  const project=draw(yaw,pitch,zoom,selected)
  const box=stage.getBoundingClientRect()
  parts.forEach(([,point,,,,right],i)=>{
    const [x,y]=project(point),b=buttons[i].getBoundingClientRect()
    const tx=(right?b.left:b.right)-box.left,ty=b.top+b.height/2-box.top
    const [line,dot]=lines[i],active=i===selected-1
    line.setAttribute('d',`M${x} ${y} L${(tx+x)/2} ${ty} H${tx}`)
    line.setAttribute('stroke',active?'#007665':'#879591')
    line.setAttribute('stroke-width',active?2:1)
    dot.setAttribute('cx',x);dot.setAttribute('cy',y)
    dot.setAttribute('fill',active?'#007665':'#dc511b')
    if(active) {
      const dest=innerWidth<=950?`L${w-9} ${h-10} H${w*.7} V${h}`:`V${h/2} H${w}`
      route.setAttribute('d',`M${x} ${y} L${(tx+x)/2} ${ty} H${right?w-9:9} `+
        (right?'':`V${h-9} H${w-9} `)+dest)
    }
  })
}
function turn(dx,dy){playing(false);yaw+=dx;pitch=Math.max(-1.3,Math.min(1.3,pitch+dy));dirty=true}
function magnify(factor){zoom=Math.max(.65,Math.min(2.4,zoom*factor));dirty=true}
$('#pause').onclick=()=>playing(!auto)
$('#reset').onclick=()=>{yaw=.56;pitch=.33;zoom=1;dirty=true;playing(!reduced.matches)}
$('#minus').onclick=()=>magnify(1/1.15)
$('#plus').onclick=()=>magnify(1.15)
canvas.onwheel=e=>{e.preventDefault();magnify(Math.exp(-e.deltaY*.001))}
const touches=new Map()
function distance(){const [a,b]=touches.values();return Math.hypot(a.clientX-b.clientX,a.clientY-b.clientY)}
canvas.onpointerdown=e=>{canvas.setPointerCapture(e.pointerId);touches.set(e.pointerId,e);playing(false)}
canvas.onlostpointercapture=e=>touches.delete(e.pointerId)
canvas.onpointermove=e=>{
  const last=touches.get(e.pointerId)
  if(!last)return
  const d=touches.size===2?distance():0
  touches.set(e.pointerId,e)
  if(d)magnify(distance()/d)
  else turn((e.clientX-last.clientX)*.009,(e.clientY-last.clientY)*.008)
}
canvas.onkeydown=e=>{
  const keys={ArrowUp:[0,.1],ArrowDown:[0,-.1],ArrowLeft:[-.12,0],ArrowRight:[.12,0]}
  if(keys[e.key])turn(...keys[e.key])
  else if(['+','=','-'].includes(e.key))magnify(e.key==='-'?.9:1.1)
  else return
  e.preventDefault()
}
new ResizeObserver(()=>dirty=true).observe(stage)
reduced.onchange=()=>playing(!reduced.matches)
select(1);playing(auto)
let last=0
function frame(t){
  if(auto)yaw+=Math.min(60,t-last)*.00014
  last=t
  if(auto||dirty){render();dirty=false}
  requestAnimationFrame(frame)
}
try{
  draw=await createViewer(canvas)
  render()
  $('#loading').hidden=true
  requestAnimationFrame(frame)
}catch(e){
  console.error(e)
  $('#loading').textContent='The model needs WebGL. See the photos and print files below.'
}

