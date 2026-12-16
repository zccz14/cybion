import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react"
import { CheckIcon, ChevronDownIcon, SearchIcon } from "lucide-react"

import { copyFor } from "../copy"
import { filterModelCatalogs, type ModelCatalog } from "../lib/model-catalog"
import { cn } from "../lib/utils"
import { Button } from "../ui/button"
import { Input } from "../ui/input"
import { Popover, PopoverContent, PopoverTrigger } from "../ui/popover"

/**
 * The model picker: a compact trigger over a popover with a search box and a
 * height-capped scrolling list. Groups come in already ordered (recently used
 * first, then the account's upstreams), and the search narrows both the model
 * names and the groups without losing that order.
 */
export function ModelSelect({
  id, value, groups, language, disabled, onChange,
}: {
  id?: string
  value: string
  groups: ModelCatalog[]
  language: "en" | "zh"
  disabled?: boolean
  onChange: (model: string) => void
}) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState("")
  const [activeIndex, setActiveIndex] = useState(0)
  const inputRef = useRef<HTMLInputElement>(null)
  const listboxId = `model-select-${useId().replace(/:/g, "")}`
  const visibleGroups = filterModelCatalogs(groups, query)
  const options = visibleGroups.flatMap((group) => group.models)
  const active = options.length === 0 ? -1 : Math.min(activeIndex, options.length - 1)
  const renderedGroups = visibleGroups.map((group, index) => ({
    group,
    start: visibleGroups.slice(0, index).reduce((total, earlier) => total + earlier.models.length, 0),
  }))

  useEffect(() => {
    if (!open || active < 0) return
    document.getElementById(`${listboxId}-option-${active}`)?.scrollIntoView?.({ block: "nearest" })
  }, [active, listboxId, open])

  function handleOpenChange(next: boolean) {
    setOpen(next)
    setQuery("")
    setActiveIndex(0)
  }

  function choose(model: string) {
    onChange(model)
    handleOpenChange(false)
  }

  function handleSearchKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (options.length === 0) return
    if (event.key === "ArrowDown") {
      event.preventDefault()
      setActiveIndex((active + 1) % options.length)
    } else if (event.key === "ArrowUp") {
      event.preventDefault()
      setActiveIndex((active - 1 + options.length) % options.length)
    } else if (event.key === "Enter" && active >= 0) {
      event.preventDefault()
      choose(options[active])
    }
  }

  return <Popover open={open} onOpenChange={handleOpenChange}>
    <PopoverTrigger asChild>
      <Button
        id={id}
        type="button"
        variant="outline"
        role="combobox"
        aria-label={copyFor(language, "model")}
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-controls={open ? listboxId : undefined}
        className="w-full justify-between px-2.5 font-normal"
        disabled={disabled}
      >
        <span className="truncate">{value}</span>
        <ChevronDownIcon className="size-4 text-muted-foreground" />
      </Button>
    </PopoverTrigger>
    <PopoverContent
      side="bottom"
      align="start"
      collisionPadding={8}
      className="flex max-h-[min(20rem,var(--radix-popover-content-available-height))] w-[var(--radix-popover-trigger-width)] min-w-56 max-w-[var(--radix-popover-content-available-width)] flex-col gap-0 overflow-y-auto overscroll-contain p-0 duration-0 data-closed:animate-none"
      onOpenAutoFocus={(event) => {
        event.preventDefault()
        inputRef.current?.focus()
      }}
    >
      <div className="sticky top-0 z-10 flex items-center gap-2 border-b border-border bg-popover px-2.5 py-1.5">
        <SearchIcon className="size-4 shrink-0 text-muted-foreground" />
        <Input
          ref={inputRef}
          type="search"
          aria-label={copyFor(language, "modelSearchPlaceholder")}
          aria-controls={listboxId}
          aria-activedescendant={active >= 0 ? `${listboxId}-option-${active}` : undefined}
          placeholder={copyFor(language, "modelSearchPlaceholder")}
          autoComplete="off"
          spellCheck={false}
          value={query}
          onChange={(event) => {
            setQuery(event.target.value)
            setActiveIndex(0)
          }}
          onKeyDown={handleSearchKeyDown}
          className="h-7 border-0 bg-transparent px-0 py-0 text-sm shadow-none focus-visible:ring-0 dark:bg-transparent"
        />
      </div>
      <div
        id={listboxId}
        role="listbox"
        aria-label={copyFor(language, "model")}
        className="max-h-64 overflow-y-auto overscroll-contain p-1"
      >
        {visibleGroups.length === 0 && <p data-slot="model-search-empty" className="px-1.5 py-2 text-xs text-muted-foreground">{copyFor(language, "modelSearchEmpty")}</p>}
        {renderedGroups.map(({ group, start }, index) => (
          <div key={index} role="group" aria-label={group.name || undefined} className="py-0.5">
            {group.name && <div data-slot="model-group-label" className="px-1.5 py-1 text-xs text-muted-foreground">{group.name}</div>}
            {group.models.map((model, modelIndex) => {
              const optionIndex = start + modelIndex
              const selected = model === value
              return <div
                key={model}
                id={`${listboxId}-option-${optionIndex}`}
                role="option"
                aria-selected={selected}
                data-slot="model-option"
                tabIndex={-1}
                title={model}
                onMouseEnter={() => setActiveIndex(optionIndex)}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => choose(model)}
                className={cn(
                  "relative flex w-full cursor-default items-center gap-1.5 rounded-md py-1 pr-8 pl-1.5 text-sm outline-hidden select-none",
                  optionIndex === active && "bg-accent text-accent-foreground",
                )}
              >
                <span className="truncate">{model}</span>
                {selected && <CheckIcon className="pointer-events-none absolute right-2 size-4" />}
              </div>
            })}
            {group.error && <div data-slot="model-group-error" className="px-1.5 py-1 text-xs text-destructive">{group.error}</div>}
          </div>
        ))}
      </div>
    </PopoverContent>
  </Popover>
}
