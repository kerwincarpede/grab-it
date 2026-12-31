import { useEffect, useState } from "react";

export function useAway() {
  const [out, setOut] = useState(true);
  const [typing, setTyping] = useState(false);

  useEffect(() => {
    const stopTyping = () => setTyping(false);
    window.addEventListener("blur", stopTyping);
    return () => window.removeEventListener("blur", stopTyping);
  }, []);

  return {
    away: out && !typing,
    setTyping,
    entered: () => setOut(false),
    exited: () => setOut(true),
    stayed: () => {
      setOut(false);
      setTyping(false);
    },
  };
}
