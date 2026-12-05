import Image from "next/image"
import { cn } from "@/lib/utils"

export function RavaMark({
  className,
  priority = false,
}: {
  className?: string
  priority?: boolean
}) {
  return (
    <Image
      src="/rava-mark.png"
      alt=""
      width={320}
      height={320}
      priority={priority}
      className={cn("rava-mark", className)}
      aria-hidden="true"
    />
  )
}
