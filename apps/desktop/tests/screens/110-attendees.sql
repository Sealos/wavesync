-- Attendees for the design critique.
INSERT INTO
  session_participants (
    id,
    session_id,
    human_id,
    display_name,
    email,
    source
  )
VALUES
  (
    'sp-critique-maya',
    's-critique',
    'h-maya',
    'Maya Chen',
    'maya@northwind.example',
    'manual'
  ),
  (
    'sp-critique-priya',
    's-critique',
    'h-priya',
    'Priya Patel',
    'priya@northwind.example',
    'manual'
  );
