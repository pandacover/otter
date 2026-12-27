// @ts-nocheck
// Materials are owned by the decoded model. A separate preview reuses the
// compiled program while sliders move, and never touches shared GLB textures.
import { Color, MeshStandardMaterial, Vector3, Vector4 } from 'three'

const functions = `
varying vec3 vStudioCoord;
uniform vec3 studioA, studioB;
uniform vec4 studioSource, studioLinks;
float studioHash(vec3 p) {
  p = fract(p * vec3(.1031, .1030, .0973));
  p += dot(p, p.yxz + 33.33);
  return fract((p.x + p.y) * p.z);
}
float studioNoise(vec3 p) {
  vec3 f=fract(p), i=floor(p);
  f=f*f*(3.-2.*f);
  return mix(
    mix(mix(studioHash(i),studioHash(i+vec3(1,0,0)),f.x),
        mix(studioHash(i+vec3(0,1,0)),studioHash(i+vec3(1,1,0)),f.x),f.y),
    mix(mix(studioHash(i+vec3(0,0,1)),studioHash(i+vec3(1,0,1)),f.x),
        mix(studioHash(i+vec3(0,1,1)),studioHash(i+vec3(1,1,1)),f.x),f.y),f.z);
}
float studioFac(vec3 p) {
  if (studioSource.x < .5) return mod(dot(floor(p),vec3(1.)),2.);
  if (studioSource.x < 1.5) return .65*studioNoise(p)+.25*studioNoise(p*2.)+.1*studioNoise(p*4.);
  return clamp(p.x,0.,1.);
}
`

function makePreview(mesh) {
  const geometry=mesh.geometry
  if (!geometry.boundingBox) geometry.computeBoundingBox()
  const box=geometry.boundingBox
  const uniforms={
    studioMin:{value:box.min.clone()},
    studioSize:{value:box.getSize(new Vector3()).max(new Vector3(1e-6,1e-6,1e-6))},
    studioA:{value:new Color()},studioB:{value:new Color()},
    studioSource:{value:new Vector4()},studioLinks:{value:new Vector4()},
  }
  const mat=new MeshStandardMaterial({side:mesh.material.side})
  mat.onBeforeCompile=program=>{
    Object.assign(program.uniforms,uniforms)
    program.vertexShader='varying vec3 vStudioCoord; uniform vec3 studioMin, studioSize;\n'+
      program.vertexShader.replace('#include <begin_vertex>',`#include <begin_vertex>
        vec3 coord=(position-studioMin)/studioSize;
        vStudioCoord=vec3(coord.x,1.-coord.z,coord.y);`)
    program.fragmentShader=functions+program.fragmentShader
      .replace('#include <map_fragment>',`
        float fac=studioFac(vStudioCoord*studioSource.y);
        float edgeA=max(0.,studioSource.z-.25),edgeB=min(1.,studioSource.z+.25);
        float ramp=clamp((fac-edgeA)/(edgeB-edgeA),0.,1.);
        diffuseColor.rgb=mix(studioA,studioB,ramp*studioLinks.x);`)
      .replace('#include <roughnessmap_fragment>',`#include <roughnessmap_fragment>
        roughnessFactor=mix(roughnessFactor,fac,studioLinks.y);`)
      .replace('#include <normal_fragment_maps>',`#include <normal_fragment_maps>
        normal=normalize(normal-vec3(dFdx(fac),dFdy(fac),0.)*studioLinks.z*studioSource.w*4.);`)
  }
  return {
    material:mat,
    update(graph) {
      uniforms.studioA.value.set(graph.a)
      uniforms.studioB.value.set(graph.b)
      uniforms.studioSource.value.set(['checker','noise','gradient'].indexOf(graph.source),graph.scale,graph.split,graph.bump)
      uniforms.studioLinks.value.set(+graph.linkColor,+graph.linkRoughness,+graph.linkNormal,0)
      mat.metalness=graph.metallic
      mat.roughness=graph.roughness
    },
  }
}

export function shaderPreview(model, name, material, graph, wire, commit) {
  const group=model?.names.get(name)
  if (!group || group.ambiguous) return false
  const targets=group.meshes.filter(m=>!Array.isArray(m.material)&&
    (material?(m.zeroOriginal??m.material).name===material:group.meshes.length===1))
  for (const mesh of targets) {
    if (commit) mesh.zeroGraph=graph
    const recipe=graph??mesh.zeroGraph
    if (!recipe) {
      if (mesh.zeroPreview) mesh.material=mesh.zeroOriginal
      continue
    }
    if (!mesh.zeroPreview) {
      mesh.zeroOriginal=mesh.material
      mesh.zeroPreview=makePreview(mesh)
      model.materials.add(mesh.zeroPreview.material)
    }
    mesh.zeroPreview.update(recipe)
    mesh.material=mesh.zeroPreview.material
    mesh.material.wireframe=wire
  }
  return targets.length>0
}
