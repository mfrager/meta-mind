import { MISSING_BINDINGS_NOTE } from "@/lib/bindings/note.ts";

/** Plain note for saved views whose binding is gone. */
export function MissingBindingsNote() {
  return (
    <p data-missing-bindings className="text-muted-foreground text-sm">
      {MISSING_BINDINGS_NOTE}
    </p>
  );
}
