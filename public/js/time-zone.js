// Tells the server the browser's time zone, in a cookie, so times of day can be read on the
// visitor's own clock (an item's hours of the day). A page drawn on a guessed clock (realm
// time, marked data-tz-guessed) is reloaded once the cookie is set; never again after, as the
// cookie then matches. Nothing happens without JavaScript or cookies: realm time stays.
(() => {
  let zone;
  try {
    zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  } catch {
    return;
  }
  if (!zone || !/^[A-Za-z][A-Za-z0-9/_+-]{0,63}$/.test(zone)) return;
  const read = () => document.cookie.match(/(?:^|; )zesquad_tz=([^;]*)/)?.[1];
  if (read() === zone) return;
  document.cookie = `zesquad_tz=${zone}; Path=/; Max-Age=31536000; SameSite=Lax`;
  // Only reload when the cookie took, so a browser refusing cookies doesn't loop.
  if (read() === zone && document.querySelector("[data-tz-guessed]")) {
    location.reload();
  }
})();
