import { useLayoutEffect, useRef, useState } from "react";

import { drawDesk } from "../deskPreview";
import type { DeskPictures, DeskPreview } from "../ipc/client";

const MOST_WIDE = 680;
const MOST_HIGH = 220;

/** The drawing of a saved desk, as wide as there is room for so its names stay readable. */
export function DeskPicture({ desk, photos }: { desk: DeskPreview; photos?: DeskPictures }) {
  const place = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(MOST_WIDE);

  useLayoutEffect(() => {
    const el = place.current!;
    const measure = () => setWidth(Math.min(MOST_WIDE, el.clientWidth || MOST_WIDE));
    measure();
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, []);
  useLayoutEffect(() => {
    place.current!.replaceChildren(drawDesk(desk, width, MOST_HIGH, undefined, photos));
  }, [desk, width, photos]);

  return <div ref={place} />;
}
