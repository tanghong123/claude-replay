// How long the app's toast stays up (#s1423): long enough to read what it says.

/** The milliseconds `message` stays: 1.9 s up to 40 characters, then 60 ms more for each further
 *  one, 12 s at most. */
function toastTime(message) {
  return Math.min(12000, 1900 + 60 * Math.max(0, String(message).length - 40));
}

export { toastTime };
