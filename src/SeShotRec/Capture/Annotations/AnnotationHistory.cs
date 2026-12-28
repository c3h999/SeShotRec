namespace SeShotRec.Capture.Annotations;

public sealed class AnnotationHistory
{
    private readonly List<AnnotationItem> _items = [];
    private readonly Stack<AnnotationItem> _redoStack = new();

    public IReadOnlyList<AnnotationItem> Items => _items;
    public bool CanUndo => _items.Count > 0;
    public bool CanRedo => _redoStack.Count > 0;

    public event Action? Changed;

    public void Add(AnnotationItem item)
    {
        _items.Add(item);
        _redoStack.Clear();
        Changed?.Invoke();
    }

    public void Undo()
    {
        if (_items.Count == 0) return;
        AnnotationItem last = _items[^1];
        _items.RemoveAt(_items.Count - 1);
        _redoStack.Push(last);
        Changed?.Invoke();
    }

    public void Redo()
    {
        if (_redoStack.Count == 0) return;
        AnnotationItem item = _redoStack.Pop();
        _items.Add(item);
        Changed?.Invoke();
    }

    public void Clear()
    {
        _items.Clear();
        _redoStack.Clear();
        Changed?.Invoke();
    }
}
