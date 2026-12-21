// Tooltips: an element with data-tip="<id>" shows the popover with that id beside it, on
// hover or keyboard focus, and on a tap on touch screens (a tap on a link inside still follows
// it). Esc, or a tap elsewhere, hides it. Without script, or without the Popover API, the
// tips stay hidden and the page is the same.
(() => {
  if (!HTMLElement.prototype.showPopover) return;
  const GAP = 8; // px between trigger and tip, and kept from the viewport's edges
  let open = null; // { trigger, tip }
  let touch = false; // the last pointer down was a finger

  const tipOf = (trigger) => {
    const tip = document.getElementById(trigger.dataset.tip);
    return tip && tip.hasAttribute("popover") ? tip : null;
  };

  // Beside the trigger, right if there's room, else left; else below or above. Clamped into
  // the viewport either way.
  const place = (trigger, tip) => {
    const t = trigger.getBoundingClientRect();
    const w = tip.offsetWidth;
    const h = tip.offsetHeight;
    const vw = document.documentElement.clientWidth;
    const vh = document.documentElement.clientHeight;
    let left;
    let top = t.top;
    if (t.right + GAP + w <= vw - GAP) left = t.right + GAP;
    else if (t.left - GAP - w >= GAP) left = t.left - GAP - w;
    else {
      left = t.left;
      top = t.bottom + GAP + h <= vh - GAP ? t.bottom + GAP : t.top - GAP - h;
    }
    tip.style.left = `${Math.max(GAP, Math.min(left, vw - GAP - w))}px`;
    tip.style.top = `${Math.max(GAP, Math.min(top, vh - GAP - h))}px`;
  };

  const hide = () => {
    if (!open) return;
    if (open.tip.matches(":popover-open")) open.tip.hidePopover();
    open = null;
  };

  const show = (trigger) => {
    const tip = tipOf(trigger);
    if (!tip) return;
    if (open && open.tip === tip) return;
    hide();
    trigger.setAttribute("aria-describedby", tip.id);
    tip.showPopover();
    place(trigger, tip);
    open = { trigger, tip };
  };

  const triggerOf = (e) => (e.target instanceof Element ? e.target.closest("[data-tip]") : null);

  document.addEventListener("pointerdown", (e) => {
    touch = e.pointerType === "touch";
  }, true);

  // pointerenter/leave don't bubble; over/out do, and relatedTarget tells a real exit.
  document.addEventListener("pointerover", (e) => {
    if (e.pointerType === "touch") return;
    const trigger = triggerOf(e);
    if (trigger) show(trigger);
  });
  document.addEventListener("pointerout", (e) => {
    if (e.pointerType === "touch" || !open) return;
    const trigger = triggerOf(e);
    if (trigger === open.trigger && !trigger.contains(e.relatedTarget)) hide();
  });

  // A tap focuses too; the click below handles taps.
  document.addEventListener("focusin", (e) => {
    if (touch) return;
    const trigger = triggerOf(e);
    if (trigger) show(trigger);
  });
  document.addEventListener("focusout", (e) => {
    if (open && open.trigger.contains(e.target) && !open.trigger.contains(e.relatedTarget)) hide();
  });

  document.addEventListener("click", (e) => {
    if (!touch) return;
    // A tap inside the open tip keeps it (a tip may sit inside its trigger).
    if (open && open.tip.contains(e.target)) return;
    const trigger = triggerOf(e);
    if (!trigger) {
      hide();
      return;
    }
    if (e.target.closest("a[href]")) return; // links still go where they go
    if (open && open.trigger === trigger) hide();
    else show(trigger);
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") hide();
  });
  // The tip is fixed in place; rather than chase a scrolling trigger, let it go.
  addEventListener("scroll", hide, { passive: true, capture: true });
  addEventListener("resize", hide, { passive: true });
})();
