// Something that is not there. The renderer leaves its parts out.
import look;

struct Hidden : ILook
{
    Surface look(Spot spot) { return Surface.of(spot); }
}
