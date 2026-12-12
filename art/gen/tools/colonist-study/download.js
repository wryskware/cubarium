// Build a skinned glTF from the same exposed cells and corner weights as the preview.
// The native writer supplies the entire armature, including rest, walk and inverse binds.
function makeGLB(){
  const {nodes,skins,animations,blocks}=kit.rigs[look.build];
  const primitives=[], accessors=[], bufferViews=[], materials=[], binary=[];
  const doc={
    asset:{version:'2.0',generator:'Cubarium colonist workshop'},scene:0,scenes:[{nodes:[0,1]}],
    nodes,skins,animations,meshes:[{name:nodes[0].name,primitives}],materials,accessors,bufferViews,
    extras:{fineVoxelMetres:kit.pitch,selection:choices()}
  };
  const rgb=coloursForLook().map(c=>c<=.04045?c/12.92:((c+.055)/1.055)**2.4);
  let length=0;
  function add(data,type,componentType,count,target,limits){
    // Float tracks, uint indices and four bytes of joints per vertex are all aligned.
    const bufferView=bufferViews.length;
    bufferViews.push({buffer:0,byteOffset:length,byteLength:data.byteLength,target});
    binary.push(data);length+=data.byteLength;
    accessors.push({bufferView,type,componentType,count,...limits});
    return accessors.length-1;
  }
  for(const block of blocks){
    const data=new Float32Array(decode(block.data));
    const bounds=block.bounds?{min:[data[0]],max:[data[data.length-1]]}:undefined;
    add(data,block.type,5126,block.count,undefined,bounds);
  }
  const groups=partNames.map(()=>[]);
  for(let f=0;f<count;f++){
    const i=f*9,p=(faces[i]-ox)*sx+(faces[i+1]-oy)*sy+faces[i+2]-oz;
    groups[owners[p]].push(f);
  }
  // One material slot per visible part for selecting and recolouring it in Blender.
  for(const [part,group] of groups.entries()){
    if(!group.length) continue;
    const size=group.length*4;
    const position=new Float32Array(size*3), normal=new Float32Array(size*3);
    const colour=new Float32Array(size*3), joints=new Uint8Array(size*4);
    const weights=new Float32Array(size*4), indices=new Uint32Array(group.length*6);
    const max=[-Infinity,-Infinity,-Infinity],min=[Infinity,Infinity,Infinity];
    const seen=new Map(), corners=[0,0,0,0], cell=[0,0,0];
    let m=0,t=0;
    for(const f of group){
      const i=f*9,d=faces[i+3],axis=d>>1,ink=faces[i+8];
      const u=(axis+1)%3, v=(axis+2)%3;
      for(let c=0;c<4;c++){
        cell[axis]=faces[i+axis]+(d&1);
        cell[u]=faces[i+u]+(c===1||c===2?1:0);
        cell[v]=faces[i+v]+(c>=2?1:0);
        const location=(cell[0]-ox)*DX+(cell[1]-oy)*Z+cell[2]-oz;
        const key=(location*6+d)*kit.palette.length+ink;
        let index=seen.get(key);
        if(index===undefined){
          index=m++;seen.set(key,index);
          for(let a=0;a<3;a++){
            const coord=cell[a]*kit.pitch*(a===2?-1:1);
            position[3*index+a]=coord;
            colour[3*index+a]=rgb[3*ink+a];
            max[a]=Math.max(max[a],coord);min[a]=Math.min(min[a],coord);
          }
          normal[3*index+axis]=((d&1)?1:-1)*(axis===2?-1:1);
          let total=0;
          for(let k=0;k<4;k++){
            const word=skinPairs[16*f+4*c+k];
            joints[4*index+k]=word&31;
            weights[4*index+k]=word>>>5;
            total+=word>>>5;
          }
          for(let k=0;k<4;k++) weights[4*index+k]/=total;
        }
        corners[c]=index;
      }
      // Mirror the transverse axis and reverse the outward winding accordingly.
      const a=(d&1)?3:1;
      indices[t++]=corners[0];indices[t++]=corners[a];indices[t++]=corners[2];
      indices[t++]=corners[0];indices[t++]=corners[2];indices[t++]=corners[4-a];
    }
    const attributes={
      POSITION:add(position.subarray(0,m*3),'VEC3',5126,m,34962,{min,max}),
      NORMAL:add(normal.subarray(0,m*3),'VEC3',5126,m,34962),
      COLOR_0:add(colour.subarray(0,m*3),'VEC3',5126,m,34962),
      JOINTS_0:add(joints.subarray(0,m*4),'VEC4',5121,m,34962),
      WEIGHTS_0:add(weights.subarray(0,m*4),'VEC4',5126,m,34962)
    };
    const material=materials.length;
    materials.push({name:partNames[part],pbrMetallicRoughness:{metallicFactor:0,roughnessFactor:1}});
    primitives.push({attributes,indices:add(indices,'SCALAR',5125,indices.length,34963),material});
  }
  doc.buffers=[{byteLength:length}];
  const json=new TextEncoder().encode(JSON.stringify(doc));
  const pad=new Uint8Array((4-json.length%4)%4).fill(32);
  const n=json.length+pad.length;
  return new Blob([new Uint32Array([0x46546c67,2,28+n+length,n,0x4e4f534a]),json,pad,
                   new Uint32Array([length,0x004e4942]),...binary],{type:'model/gltf-binary'});
}
$('download').onclick=()=>{
  try{
    download(makeGLB(),look.field?'-field.glb':'-base.glb');
    $('feedback').textContent='GLB prepared with rest and walk clips.';
  }catch{
    $('feedback').textContent='GLB export failed. Save the choices as JSON to rebuild this model.';
  }
};
