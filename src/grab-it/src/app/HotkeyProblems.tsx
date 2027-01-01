interface HotkeyProblemsProps {
  problems: string[];
}

function HotkeyProblems({ problems }: HotkeyProblemsProps) {
  if (problems.length === 0) return null;
  return (
    <div className="hotkey-problems" role="status" aria-label="Hotkeys that are not working">
      {problems.map((problem) => (
        <p className="status-warning" key={problem}>
          {problem}
        </p>
      ))}
    </div>
  );
}

export default HotkeyProblems;
