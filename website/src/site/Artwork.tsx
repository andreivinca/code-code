import logo from "../../../assets/code-code.svg?no-inline";

// Three planes share the same isometric grid. The top plane carries the IDE mark.
export function Artwork() {
  return (
    <svg className="art" viewBox="0 0 400 320" fill="none" aria-hidden="true">
      <defs>
        <pattern id="grid" width="32" height="16" patternUnits="userSpaceOnUse">
          <path
            d="M0 0L32 16M0 16L32 0"
            stroke="currentColor"
            strokeOpacity=".15"
            strokeWidth=".65"
          />
        </pattern>
        <pattern
          id="engraving"
          width="4"
          height="4"
          patternUnits="userSpaceOnUse"
        >
          <path d="M1 0v4" stroke="currentColor" strokeWidth="1.25" />
        </pattern>
        <pattern
          id="pinholes"
          width="12"
          height="12"
          patternUnits="userSpaceOnUse"
        >
          <circle cx="6" cy="6" r="1" fill="currentColor" opacity=".6" />
        </pattern>
        <radialGradient id="fade">
          <stop offset=".46" stopColor="white" />
          <stop offset="1" stopColor="white" stopOpacity="0" />
        </radialGradient>
        <mask id="crop">
          <ellipse cx="198" cy="161" rx="232" ry="172" fill="url(#fade)" />
        </mask>
      </defs>
      <g mask="url(#crop)">
        <rect width="400" height="320" fill="url(#grid)" />
      </g>
      <g
        stroke="currentColor"
        strokeDasharray="3 5"
        opacity=".65"
        strokeWidth=".8"
      >
        <path d="M80 52v200M304 52v200M192 2v313M14 174l337-169M33 8l348 174M0 136l355 178M384 136L34 311" />
      </g>
      {[2, 1, 0].map((n) => (
        <g
          key={n}
          transform={`translate(192 ${98 + n * 55})`}
          stroke="currentColor"
          strokeLinejoin="round"
        >
          <path d="M-112 0v11L0 67l112-56V0" fill="var(--bg)" />
          <path
            d="M-112 0v11L0 67V56Z"
            fill="url(#engraving)"
            opacity={1 - n * 0.25}
          />
          <path
            d="M0 56v11l112-56V0Z"
            fill="currentColor"
            fillOpacity={0.56 - n * 0.18}
          />
          <path d="M0 -56L112 0L0 56L-112 0Z" fill="var(--bg)" />
          <path
            d="M0 -56L112 0L0 56L-112 0Z"
            fill={n ? "currentColor" : "var(--plate)"}
            fillOpacity={n ? 0.13 : 1}
          />
          <path
            d="M0 -49L98 0L0 49L-98 0Z"
            stroke={n ? "currentColor" : "#222424"}
            strokeWidth=".75"
            strokeOpacity=".6"
          />
          {n > 0 && (
            <path
              d="M0 -48L96 0L0 48L-96 0Z"
              stroke="none"
              fill="url(#pinholes)"
            />
          )}
          <path d="M112 0l32 -16h26" strokeWidth=".8" />
          <rect
            x="170"
            y="-19"
            width="6"
            height="6"
            fill={n ? "var(--bg)" : "currentColor"}
          />
        </g>
      ))}
      <image
        href={logo}
        x="-46"
        y="-46"
        width="92"
        height="92"
        transform="matrix(.78 -.39 .78 .39 192 98)"
      />
      {[
        [80, 52],
        [80, 252],
        [304, 52],
        [304, 252],
        [192, 291],
        [35, 150],
        [350, 150],
      ].map(([x, y]) => (
        <path
          key={x + "-" + y}
          d={`M${x - 4} ${y}h8m-4 -4v8`}
          stroke="currentColor"
        />
      ))}
    </svg>
  );
}
