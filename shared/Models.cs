namespace ScreenAsk.Shared;

public sealed record Destination(string? Id, string Title)
{
    public static readonly Destination Scratch = new(null, "Scratch");
    public override string ToString() => Title;
}

public sealed record Submission(Destination Target, string Prompt, byte[] Png, string RequestId);
