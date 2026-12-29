<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512" shape-rendering="crispEdges">
  <title>Compare</title>
  <desc>Two pages in pixels: a pale reference page and a second in the main color with a line highlighted, each with a hard shadow.</desc>
  <!-- A 16 by 16 grid of 28 unit pixels. Each color is one path of rectangles,
       with a hairline stroke of its own so no seam shows between neighbors. -->
  <path fill="{{ icon_shadow }}" stroke="{{ icon_shadow }}" d="M88 116h168v336h-168zM312 116h168v336h-168z"/>
  <path fill="{{ icon_paper }}" stroke="{{ icon_paper }}" d="M60 88h168v336h-168z"/>
  <path fill="{{ icon_main }}" stroke="{{ icon_main }}" d="M88 116h112v28h-112zM284 88h168v336h-168z"/>
  <path fill="{{ icon_paper }}" stroke="{{ icon_paper }}" d="M312 116h112v28h-112z"/>
  <path fill="{{ icon_ink }}" stroke="{{ icon_ink }}" d="M88 172h112v28h-112zM88 228h84v28h-84zM88 284h112v28h-112zM88 368h56v28h-56z"/>
  <path fill="{{ icon_shadow }}" stroke="{{ icon_shadow }}" d="M312 172h112v28h-112zM312 228h84v28h-84zM312 284h56v28h-56z" opacity=".45"/>
  <path fill="{{ icon_mark }}" stroke="{{ icon_mark }}" d="M312 340h112v56h-112z"/>
  <path fill="{{ icon_shadow }}" stroke="{{ icon_shadow }}" d="M340 368h56v6h-56z" opacity=".4"/>
</svg>
