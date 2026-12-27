<script lang="ts">
  import { call } from './bridge'
  let { name, cwd }: {name:string; cwd:string} = $props()
  let icon = $state<string | null>(null)
  $effect(() => {
    let current = true
    icon = null
    void call<string | null>('git','projectIcon',{cwd}).then(src=>{
      if (current) icon = src
    }).catch(()=>{}) // Missing and offline folders keep the local illustration.
    return () => { current = false }
  })
  // Small, stable illustrations keep projects recognizable even when reordered.
  const palette = [
    ['#8292ff','#f6ecff','#4548a1','#252456'],
    ['#ffab75','#ffed97','#d85642','#722944'],
    ['#7ed7bf','#fff5b3','#258f84','#154451'],
    ['#e8a5d6','#fff2ca','#aa5197','#4b295c'],
    ['#76c8fc','#fcfeff','#2d7bb8','#142c53'],
    ['#f6d96d','#fffae0','#b88635','#453747'],
  ]
  const seed = $derived(Array.from(name).reduce((v,c)=>(v*31+c.charCodeAt(0))>>>0,0))
  const colors = $derived(palette[seed%palette.length])
</script>
{#if icon}
  <img src={icon} alt="" draggable="false" onerror={()=>icon=null}/>
{:else}
<svg viewBox="0 0 48 48" aria-hidden="true">
  <rect width="48" height="48" fill={colors[0]}/>
  <circle cx={seed%2 ? 33:15} cy="17" r="10" fill={colors[1]}/>
  {#if seed%3 === 0}
    <path d="M0 21 9 17 16 25 23 20 30 26 48 16V48H0" fill={colors[2]}/>
    <path d="M0 26Q14 34 35 27L48 23V48H0" fill={colors[3]}/>
    <path d="M27 28V13h5v15M25 14l4-4 5 4" fill={colors[3]}/>
    <path d="M28 16h3v3h-3" fill={colors[1]}/>
  {:else if seed%3 === 1}
    <path d="M0 34 17 11 29 26 36 21 48 30V48H0" fill={colors[2]}/>
    <path d="M9 22 17 11 25 21 18 18 16 21 14 18" fill={colors[1]}/>
    <path d="M0 30 13 24 31 35 48 24V48H0" fill={colors[3]}/>
  {:else}
    <path d="M0 22Q8 17 22 25T48 23V48H0" fill={colors[2]}/>
    <path d="M0 34Q24 31 37 26L48 28V48H0M35 33l6-18 6 18m-17-2 4-12 4 12" fill={colors[3]}/>
  {/if}
  <path d="M3 9h7m2 0h2m25 1h6M2 12h4" stroke={colors[1]} opacity=".85"/>
</svg>
{/if}
<style>
  img,svg {width:21px;height:21px;flex:none;display:block;object-fit:contain}
  svg {border-radius:5px}
</style>
