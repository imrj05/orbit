"use client";

import { useEffect, useRef } from "react";

/** The share of the video that must be on screen for it to play. */
const IN_VIEW = 0.4;

/**
 * The silent product recording. It loads and plays only while it is on screen,
 * and never starts by itself for a visitor who asked for reduced motion: they
 * get the poster and the native controls. Asking for it later stops the video.
 * A visitor's own pause is kept however the page is scrolled.
 */
export function DemoVideo({
  src,
  poster,
  width,
  height,
  label,
}: {
  src: string;
  poster: string;
  width: number;
  height: number;
  label: string;
}) {
  const ref = useRef<HTMLVideoElement>(null);

  useEffect(() => {
    const video = ref.current;
    if (!video) return;
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)");

    // Whether it should be playing while in view. Only the visitor changes
    // this after mount: with the controls, or by asking for reduced motion.
    let wanted = !reduce.matches;
    // The next `pause` event is from the scroll observer, not the visitor.
    let scrolledAway = false;

    const onPlay = () => {
      wanted = true;
    };
    const onPause = () => {
      if (scrolledAway) scrolledAway = false;
      else if (video.paused) wanted = false;
    };
    const onReduce = () => {
      if (reduce.matches) {
        wanted = false;
        video.pause();
      }
    };
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry.intersectionRatio >= IN_VIEW) {
          // A browser may refuse autoplay; the poster and controls remain.
          if (wanted && !reduce.matches) video.play().catch(() => {});
        } else if (!video.paused) {
          scrolledAway = true;
          video.pause();
        }
      },
      { threshold: IN_VIEW },
    );

    video.addEventListener("play", onPlay);
    video.addEventListener("pause", onPause);
    reduce.addEventListener("change", onReduce);
    observer.observe(video);
    return () => {
      observer.disconnect();
      reduce.removeEventListener("change", onReduce);
      video.removeEventListener("pause", onPause);
      video.removeEventListener("play", onPlay);
    };
  }, []);

  return (
    <video
      ref={ref}
      src={src}
      poster={poster}
      width={width}
      height={height}
      aria-label={label}
      className="block h-auto w-full rounded-[16px] border border-edge-default bg-surface-1"
      controls
      loop
      muted
      playsInline
      preload="none"
    />
  );
}
