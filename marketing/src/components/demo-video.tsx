"use client";

import { useEffect, useRef } from "react";

/**
 * The silent product recording. It loads and plays only while it is on screen,
 * and never starts by itself for a visitor who asked for reduced motion: they
 * get the poster and the native controls. A visitor's own pause is kept when
 * the video scrolls away and back.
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
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;

    let resume = true;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry.isIntersecting) {
          // A browser may refuse autoplay; the poster and controls remain.
          if (resume) video.play().catch(() => {});
        } else {
          if (video.currentTime > 0) resume = !video.paused;
          video.pause();
        }
      },
      { threshold: 0.4 },
    );
    observer.observe(video);
    return () => observer.disconnect();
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
