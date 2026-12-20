<script lang="ts">
  // The tilted capsule of the desktop icon, traced around its long axis.
  const ribs = Array.from({ length: 31 }, (_, i) => {
    const t = i / 30
    return { x: (t - 0.5) * 45, r: 22 + 12 * Math.sin(Math.PI * t), angle: 28 - 58 * (t - 0.5) }
  })
</script>
<svg width="152" height="120" viewBox="-80 -64 160 128" aria-hidden="true">
  <defs>
    <linearGradient id="filament" x1="0" y1="0" x2="0.85" y2="1">
      <stop stop-color="var(--accent)" />
      <stop offset=".62" stop-color="var(--accent)" stop-opacity=".8"/>
      <stop offset="1" stop-color="var(--text)" stop-opacity=".8"/>
    </linearGradient>
  </defs>
  <g stroke="url(#filament)" stroke-width=".92" fill="none" transform="rotate(28)">
    {#each ribs as rib (rib.x)}
      <rect x={-rib.r} y="-48" width={2*rib.r} height="96" rx={rib.r}
        transform={'translate('+rib.x+',0) rotate('+(rib.angle-28)+')'}/>
    {/each}
  </g>
</svg>
<style>
  svg { animation:z-in .32s ease-out; display:block; margin:0 auto; max-height:15vh; }
</style>
