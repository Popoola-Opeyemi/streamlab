import * as Select from "@radix-ui/react-select";
import * as Switch from "@radix-ui/react-switch";
import * as Tooltip from "@radix-ui/react-tooltip";
import { Check, ChevronDown } from "lucide-react";
import type { ReactElement } from "react";

export function Choice<T extends string>({
  label,
  value,
  items,
  onChange,
}: {
  label: string;
  value: T;
  items: Record<T, string>;
  onChange: (value: T) => void;
}) {
  return (
    <Select.Root value={value} onValueChange={(v) => onChange(v as T)}>
      <Select.Trigger aria-label={label} className="field-select flex items-center justify-between gap-3">
        <Select.Value />
        <Select.Icon>
          <ChevronDown className="size-4" />
        </Select.Icon>
      </Select.Trigger>
      <Select.Portal>
        <Select.Content
          position="popper"
          sideOffset={4}
          className="z-[60] min-w-[var(--radix-select-trigger-width)] rounded-md border bg-popover p-1 shadow-md"
        >
          <Select.Viewport>
            {(Object.keys(items) as T[]).map((key) => (
              <Select.Item
                key={key}
                value={key}
                className="flex cursor-pointer items-center justify-between gap-4 rounded-sm px-2 py-1.5 text-sm outline-none focus:bg-accent"
              >
                <Select.ItemText>{items[key]}</Select.ItemText>
                <Select.ItemIndicator>
                  <Check className="size-4" />
                </Select.ItemIndicator>
              </Select.Item>
            ))}
          </Select.Viewport>
        </Select.Content>
      </Select.Portal>
    </Select.Root>
  );
}

export function Toggle({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (value: boolean) => void;
}) {
  return (
    <label className="flex items-center justify-between text-sm">
      {label}
      <Switch.Root
        checked={checked}
        onCheckedChange={onChange}
        className="w-9 rounded-full bg-muted-foreground p-0.5 data-[state=checked]:bg-primary"
      >
        <Switch.Thumb className="block size-4 rounded-full bg-card data-[state=checked]:translate-x-4" />
      </Switch.Root>
    </label>
  );
}

export function Tip({ text, children }: { text: string; children: ReactElement }) {
  return (
    <Tooltip.Provider>
      <Tooltip.Root>
        <Tooltip.Trigger asChild>{children}</Tooltip.Trigger>
        <Tooltip.Portal>
          <Tooltip.Content
            sideOffset={4}
            className="z-50 rounded-md bg-foreground px-2 py-1 text-xs text-background"
          >
            {text}
          </Tooltip.Content>
        </Tooltip.Portal>
      </Tooltip.Root>
    </Tooltip.Provider>
  );
}
