<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512">
  <title>Compare</title>
  <desc>Two sheets side by side: a pale reference sheet and a second in the main color with a changed line highlighted, each with a hard shadow.</desc>
  <defs>
    <linearGradient id="front" x1="0" y1="0" x2="1" y2="1">
      <stop stop-color="{{ icon_main }}"/>
      <stop offset="1" stop-color="{{ icon_main_end }}"/>
    </linearGradient>
  </defs>
  <g transform="translate(256 256) scale(1.2) translate(-256 -258)">
    <!-- Left sheet. -->
    <rect x="60" y="94" width="184" height="324" rx="26" fill="{{ icon_shadow }}" transform="translate(0 8)"/>
    <rect x="60" y="94" width="184" height="324" rx="26" fill="{{ icon_paper }}"/>
    <rect x="88" y="126" width="128" height="30" rx="15" fill="url(#front)"/>
    <g fill="{{ icon_ink }}">
      <rect x="88" y="184" width="128" height="16" rx="8"/>
      <rect x="88" y="216" width="96" height="16" rx="8"/>
      <rect x="88" y="248" width="112" height="16" rx="8"/>
      <rect x="88" y="280" width="80" height="16" rx="8"/>
      <rect x="88" y="336" width="104" height="16" rx="8"/>
    </g>
    <!-- Right sheet. -->
    <rect x="268" y="94" width="184" height="324" rx="26" fill="{{ icon_shadow }}" transform="translate(0 8)"/>
    <rect x="268" y="94" width="184" height="324" rx="26" fill="url(#front)"/>
    <rect x="296" y="126" width="128" height="30" rx="15" fill="{{ icon_paper }}"/>
    <g fill="{{ icon_shadow }}" opacity=".42">
      <rect x="296" y="184" width="128" height="16" rx="8"/>
      <rect x="296" y="216" width="96" height="16" rx="8"/>
      <rect x="296" y="248" width="112" height="16" rx="8"/>
      <rect x="296" y="280" width="80" height="16" rx="8"/>
      <rect x="296" y="336" width="104" height="16" rx="8"/>
    </g>
    <!-- The changed line, raised in the accent. -->
    <rect x="292" y="316" width="136" height="36" rx="12" fill="{{ icon_shadow }}" transform="translate(0 5)"/>
    <rect x="292" y="316" width="136" height="36" rx="12" fill="{{ icon_mark }}"/>
    <rect x="310" y="331" width="100" height="6" rx="3" fill="{{ icon_shadow }}" opacity=".4"/>
  </g>
</svg>
