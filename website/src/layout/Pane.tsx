import type { ReactNode } from "react";
import type { Panel } from "../state";
import { useDemo, panels } from "../state";
export function Pane({ name, children }: { name: Panel; children: ReactNode }) {
  const { visible, mobile, resize, isSql } = useDemo();
  return (
    <section
      aria-label={isSql && name === "Explorer" ? "Databases" : name}
      hidden={!visible.includes(name)}
      className={name}
      style={{ gridColumn: panels.indexOf(name) + 1 }}
    >
      {children}
      {!mobile && name !== panels.filter((p) => visible.includes(p)).at(-1) && (
        <div
          className="handle"
          onPointerDown={(e) => {
            const current = e.currentTarget.parentElement!;
            const all = Array.from(
              current.parentElement!.querySelectorAll<HTMLElement>(
                "section:not([hidden])",
              ),
            );
            const next = all[all.indexOf(current) + 1];
            if (!next) return;
            const sizes = Object.fromEntries(
              all.map((el) => [el.className, el.offsetWidth]),
            );
            const x = e.clientX,
              a = current.offsetWidth,
              b = next.offsetWidth;
            const move = (ev: PointerEvent) => {
              const dx = Math.max(150 - a, Math.min(b - 150, ev.clientX - x));
              resize({
                ...sizes,
                [name]: a + dx,
                [next.className]: b - dx,
              });
            };
            window.addEventListener("pointermove", move);
            window.addEventListener(
              "pointerup",
              () => window.removeEventListener("pointermove", move),
              { once: true },
            );
          }}
        />
      )}
    </section>
  );
}
