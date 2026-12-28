<script lang="ts">
  import type { Preferences } from './session'

  let { scene, thumbnail = false, muted = false }: {
    scene: Preferences['background']
    thumbnail?: boolean
    muted?: boolean
  } = $props()
</script>

{#if scene==='sunset' || scene==='alpine' || scene==='meadow'}
  <span class={['landscape',scene,{thumbnail,muted}]} aria-hidden="true"></span>
{/if}

<style>
  .landscape {
    --fade:min(42%,112px);
    --tile:6px;
    position:absolute;
    inset:0 0 auto;
    z-index:-1;
    height:clamp(33%,25cqw,46%);
    pointer-events:none;
    container-type:size;
    overflow:hidden;
    mask:linear-gradient(black 0 0) top/100% calc(100% - var(--fade) + 1px) no-repeat,
      url('/halftone.svg') center bottom/var(--tile) var(--fade) repeat-x;
  }
  /* Cover the band with one panorama. Crop the gutters between scenes. */
  .landscape::before {
    content:'';
    position:absolute;
    top:50%;
    left:50%;
    transform:translate(-50%,-50%);
    width:max(100%,457cqh);
    height:max(100%,21.9cqw);
    background:url('/panoramas.webp') center var(--position) / 100% 304% no-repeat;
  }
  .sunset {--position:.35%}
  .alpine {--position:50%}
  .meadow {--position:99.65%}
  .muted {opacity:.11}
  .thumbnail {--tile:2px;--fade:20px;height:72%}
  @media (forced-colors:active) {
    .landscape {display:none}
  }
</style>
